use super::*;

fn provider(id: &str, name: &str, protocol: &str) -> PersonalProviderListItem {
    provider_at(id, name, "https://example.com/v1", protocol)
}

fn provider_at(id: &str, name: &str, url: &str, protocol: &str) -> PersonalProviderListItem {
    PersonalProviderListItem {
        id: id.into(),
        name: name.into(),
        url: url.into(),
        model: format!("{id}-model"),
        protocol: protocol.into(),
        api_key_hint: String::new(),
        active: false,
    }
}

#[test]
fn outage_is_a_down_service_or_an_empty_quota() {
    assert_eq!(
        classify_provider_outage("unexpected status 503"),
        Some(Outage::Down)
    );
    assert_eq!(classify_provider_outage("read timeout"), Some(Outage::Down));
    assert_eq!(
        classify_provider_outage("429 too many requests"),
        Some(Outage::Down)
    );
    assert_eq!(
        classify_provider_outage("余额不足或无可用资源包"),
        Some(Outage::Quota)
    );
    assert_eq!(
        classify_provider_outage("invalid api key"),
        Some(Outage::Auth)
    );
    assert_eq!(classify_provider_outage("HTTP 401"), Some(Outage::Auth));
    assert_eq!(
        classify_provider_outage(
            "Failed to authenticate. API Error: 401 invalid access token or token expired"
        ),
        Some(Outage::Auth)
    );
    assert_eq!(classify_provider_outage("model_not_found"), None);
    assert_eq!(classify_provider_outage(""), None);
    assert_eq!(classify_provider_outage("claude-3-5-sonnet"), None);
    assert_eq!(
        classify_provider_outage("The model `gpt-x` does not exist"),
        None
    );
    assert_eq!(classify_provider_outage("model is deprecated"), None);
    assert_eq!(classify_provider_outage("模型已下线"), None);
    assert_eq!(
        classify_provider_outage("HTTP 503\nnpm warn deprecated left-pad"),
        Some(Outage::Down)
    );
}

#[test]
fn coding_plan_key_on_the_payg_address_stays_put() {
    let payg = concat!(
            "LLM HTTP 429 Too Many Requests url: https://open.bigmodel.cn/api/paas/v4/chat/completions ",
            r#"{"error":{"code":"1113","message":"余额不足或无可用资源包,请充值。"}}"#
        );
    assert_eq!(classify_provider_outage(payg), None);
    assert!(failure_needs_a_form_fix(payg));
    assert_eq!(
        classify_provider_outage(
            r#"{"error":{"code":"1315","message":"该 API Key 仅限企业编程套餐场景使用"}}"#
        ),
        None
    );
    // No pay-as-you-go address: this is a real empty balance.
    assert_eq!(
        classify_provider_outage(
            r#"{"error":{"code":"1113","message":"余额不足或无可用资源包,请充值。"}}"#
        ),
        Some(Outage::Quota)
    );
    // The coding-plan address itself running out is still an empty balance.
    let coding = concat!(
        "url: https://open.bigmodel.cn/api/coding/paas/v4/chat/completions ",
        r#"{"error":{"code":"1113","message":"余额不足或无可用资源包,请充值。"}}"#
    );
    assert_eq!(classify_provider_outage(coding), Some(Outage::Quota));
    // Qwen/Kimi 401 without a plan sentence is still a rejected key.
    assert_eq!(
            classify_provider_outage(
                "HTTP 401 invalid api-key url: https://dashscope.aliyuncs.com/compatible-mode/v1/chat/completions"
            ),
            Some(Outage::Auth)
        );
}

#[test]
fn fallback_stays_on_compatible_protocol_and_skips_a_cooled_one() {
    let providers = vec![
        provider("a", "甲", "openai"),
        provider("b", "乙", "anthropic"),
        provider("c", "丙", "openai"),
    ];
    let mut map = HashMap::new();
    let next = pick_awake_fallback(&mut map, &providers, "a", Some("openai")).unwrap();
    assert_eq!(next.id, "c");

    remember_in(&mut map, "c", Outage::Down);
    assert!(pick_awake_fallback(&mut map, &providers, "a", Some("openai")).is_none());
}

#[test]
fn dual_endpoint_provider_backs_up_both_claude_and_openai_agents() {
    let providers = vec![
        provider_at(
            "claude-raw",
            "Claude",
            "https://api.anthropic.com",
            "anthropic",
        ),
        provider_at(
            "openai-raw",
            "OpenAI",
            "https://api.openai.com/v1",
            "openai",
        ),
        provider_at(
            "deepseek",
            "DeepSeek",
            "https://api.deepseek.com/v1",
            "openai",
        ),
    ];
    let mut map = HashMap::new();
    // Claude Code (`anthropic`) skips pure OpenAI, but accepts DeepSeek even though
    // DeepSeek was saved under `openai` — DeepSeek exposes `/anthropic` on the same key.
    let for_claude = choose_after_outage(
        &mut map,
        &providers,
        "claude-raw",
        Some("anthropic"),
        Outage::Down,
    )
    .expect("dual-endpoint backup for Claude Code");
    assert_eq!(for_claude.id, "deepseek");

    // Conversely, if DeepSeek (saved under `anthropic`) fails on Codex (`openai`),
    // pure OpenAI is chosen while pure Anthropic is skipped.
    let reverse = vec![
        provider_at(
            "deepseek-anth",
            "DeepSeek",
            "https://api.deepseek.com/anthropic",
            "anthropic",
        ),
        provider_at(
            "claude-raw",
            "Claude",
            "https://api.anthropic.com",
            "anthropic",
        ),
        provider_at(
            "openai-raw",
            "OpenAI",
            "https://api.openai.com/v1",
            "openai",
        ),
    ];
    let mut map2 = HashMap::new();
    let for_codex = choose_after_outage(
        &mut map2,
        &reverse,
        "deepseek-anth",
        Some("openai"),
        Outage::Down,
    )
    .expect("openai backup for Codex");
    assert_eq!(for_codex.id, "openai-raw");
}

#[test]
fn cooldown_is_tiered_by_outage_kind_and_cleared_on_save() {
    let mut map = HashMap::new();
    remember_in(&mut map, "transient", Outage::Down);
    remember_in(&mut map, "exhausted", Outage::Quota);
    remember_in(&mut map, "bad-key", Outage::Auth);

    // After 61s, transient Down has expired while Quota and Auth still rest.
    map.get_mut("transient").unwrap().at -= Duration::from_secs(61);
    map.get_mut("exhausted").unwrap().at -= Duration::from_secs(61);
    map.get_mut("bad-key").unwrap().at -= Duration::from_secs(61);

    assert!(remaining_in(&mut map, "transient").is_none());
    assert!(!map.contains_key("transient"));
    assert!(remaining_in(&mut map, "exhausted").is_some());
    assert!(remaining_in(&mut map, "bad-key").is_some());

    // Past 30m, Quota expires too.
    map.get_mut("exhausted").unwrap().at -= ACCOUNT_COOLDOWN;
    assert!(remaining_in(&mut map, "exhausted").is_none());

    // Explicit clear (re-saving/activating a provider) drops cooldown immediately.
    remember_in(&mut map, "re-saved-test", Outage::Auth);
    with_cool(|global| remember_in(global, "re-saved-global", Outage::Quota));
    clear_provider_cooldown("re-saved-global");
    assert!(with_cool(
        |global| remaining_in(global, "re-saved-global").is_none()
    ));
}

#[test]
fn probe_one_picks_the_soonest_waking_backup_when_all_are_cooling() {
    let providers = vec![
        provider("a", "甲", "openai"),
        provider("b", "乙", "openai"),
        provider("c", "丙", "openai"),
    ];
    let mut map = HashMap::new();
    // `b` is resting for 30m (Quota, ~29m left); `c` is resting for 60s (Down, ~15s left).
    remember_in(&mut map, "b", Outage::Quota);
    map.get_mut("b").unwrap().at -= Duration::from_secs(60);
    remember_in(&mut map, "c", Outage::Down);
    map.get_mut("c").unwrap().at -= Duration::from_secs(45);

    // `a` just failed right now: even though both `b` and `c` are cooling,
    // `probeOne` tries `c` (15s left) instead of giving up.
    let switched = choose_after_outage(&mut map, &providers, "a", Some("openai"), Outage::Down)
        .expect("probe soonest cooling backup");
    assert_eq!(switched.id, "c");

    // Pre-turn check while `b` (29m left) is selected: switches to `c` (15s left).
    let pre = choose_while_cooling(&mut map, &providers, "b", Some("openai"))
        .expect("switch from long quota cooldown to nearly-awake backup");
    assert_eq!(pre.id, "c");

    // Pre-turn check while `c` itself is already the soonest to wake: stay on `c`.
    assert!(choose_while_cooling(&mut map, &providers, "c", Some("openai")).is_none());
}

#[test]
fn a_status_code_only_counts_as_its_own_token() {
    // 429 inside "gpt-4290" or "5024 errors" is a model id, not an outage.
    assert_eq!(classify_provider_outage("gpt-4290 kept failing"), None);
    assert_eq!(classify_provider_outage("proxy reported 5024 errors"), None);
    assert_eq!(
        classify_provider_outage("gateway said 5022 and hung up"),
        None
    );
    assert_eq!(
        classify_provider_outage("HTTP 502 from gateway"),
        Some(Outage::Down)
    );
}

#[test]
fn notice_names_the_provider_the_turn_will_use() {
    let next = provider("c", "丙", "openai");
    let switched = switch_to(&next, Outage::Down);
    assert_eq!(switched.notice, "刚才那家连不上，这次改用丙。");
    assert_eq!(switched.model, "c-model");
    let quota = switch_to(&next, Outage::Quota);
    assert_eq!(quota.notice, "刚才那家额度用完了，这次改用丙。");
}

#[test]
fn snapshot_provider_cooldowns_maps_remembered_in() {
    clear_provider_cooldown("snap-cool-test");
    with_cool(|map| remember_in(map, "snap-cool-test", Outage::Down));
    let rows = snapshot_provider_cooldowns();
    let hit = rows
        .iter()
        .find(|(id, _, _)| id == "snap-cool-test")
        .expect("expected snapshot row");
    assert_eq!(hit.1, "down");
    assert!(hit.2 > 0);
    clear_provider_cooldown("snap-cool-test");
}
