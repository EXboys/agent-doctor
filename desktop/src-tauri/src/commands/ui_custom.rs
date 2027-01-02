use agent_doctor_core::ui_custom::{
    default_ui_custom_dir, load_and_reconcile, load_intents, reset_customization,
    resolve_pending_update, sanitize_customization, save_customization, store_agent_merge_draft,
    undo_customization, PendingUiUpdate, UiCustomState, UiCustomization, UpdateResolution,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentCustomizeResult {
    pub state: UiCustomState,
    pub summary: String,
}

#[derive(Debug, Clone, Deserialize)]
struct AgentCustomizeResponse {
    #[serde(default)]
    summary: String,
    #[serde(default)]
    customization: Option<UiCustomization>,
    /// Full replacement contents for user.css; absent means leave it alone.
    #[serde(default)]
    user_css: Option<String>,
}

fn extract_json_block(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("```") {
        let rest = match rest.find('\n') {
            Some(idx) => &rest[idx + 1..],
            None => rest,
        };
        if let Some(end) = rest.rfind("```") {
            return rest[..end].trim();
        }
        return rest.trim();
    }
    if let (Some(start), Some(end)) = (trimmed.find('{'), trimmed.rfind('}')) {
        if start < end {
            return &trimmed[start..=end];
        }
    }
    trimmed
}

fn customize_system_prompt(zh: bool) -> &'static str {
    if zh {
        "你是客户端界面定制助手。用户会用自然语言告诉你他想怎样调整软件的外观、布局、设置页菜单/条目，或按钮文案。\n\
请根据「当前配置」和「用户要求」，输出一个严格的 JSON 对象，格式如下：\n\
{\"summary\": \"一句简短人话总结改了什么\", \"customization\": <完整的 UiCustomization JSON>, \"user_css\": \"可选，完整的 user.css 内容\"}\n\
规则：\n\
1. 只修改用户明确提到的字段，其余字段严格保留当前配置里的值；\n\
2. 颜色必须用合法的 #rrggbb 或 rgba(...) 格式，保证文字与背景有清晰对比度（切勿把文字和背景设为接近颜色）；\n\
3. 数值范围：radius_px 在 0~24，font_scale 在 0.85~1.25，side_width_px 在 180~360，content_width_px 在 760~1400；\n\
4. density 只能是 \"compact\"、\"comfortable\" 或 \"spacious\"；\n\
5. copy_zh / copy_en 只填用户明确要改的界面文案键，不要编造不存在的键；\n\
6. settings.nav / settings.items 只使用已知 id。nav：appearance、conversation、control、phone、language、feedback、about。items：theme、island、island_idle、custom_shell、voice、read_image、auto_approve、knowledge_sync、computer、browser、phone_qr、phone_channel、phone_node、phone_node_relax、phone_transcript、language、about_version、feedback。隐藏用 visible:false，调整顺序改 order（数字越小越靠前）。禁止把全部 nav 都藏掉；禁止隐藏 custom_shell（否则无法恢复定制）；\n\
7. 基础外观（颜色、圆角、字号、栏宽、松紧、设置页显隐排序、文案）优先用 customization（即 ~/.agent-doctor/custom/manifest.json）；\n\
8. 超出这些字段的进阶布局或样式，改用自定义样式文件 ~/.agent-doctor/custom/user.css：在返回 JSON 里加可选字段 \"user_css\"，值为修改后的完整 CSS 文本（基于传入的 current_user_css 修改，最多 128 KB；返回空字符串表示清空；不涉及就省略该字段）。只使用这些稳定选择器：[data-ad='app']、[data-ad='shell']、[data-ad='sidebar']、[data-ad='sessions']、[data-ad='resources']、[data-ad='main']、[data-ad='topbar']、[data-ad='messages']、[data-ad='message-user']、[data-ad='message-assistant']、[data-ad='bubble-user']、[data-ad='bubble-assistant']、[data-ad='composer']、[data-ad='composer-box']、[data-ad='composer-input']、[data-ad='settings']、[data-ad='settings-button']。不要用 display:none 隐藏 [data-ad='settings-button'] 或整个 [data-ad='settings']，也不要引入外部资源（@import、url(http...)）；\n\
9. 只改 user_css 时，customization 原样返回当前配置；\n\
10. 只输出 JSON，不要加解释或额外文字。"
    } else {
        "You are a desktop UI customization assistant. The user will describe in plain language how they want to adjust the app's appearance, layout, settings menu/rows, or copy.\n\
Given the current config and the user's request, output a single strict JSON object:\n\
{\"summary\": \"one short sentence describing what changed\", \"customization\": <full UiCustomization JSON>, \"user_css\": \"optional full user.css content\"}\n\
Rules:\n\
1. Only change fields the user asked for; keep all other fields from the current config intact.\n\
2. Colors must be valid #rrggbb or rgba(...) with readable text/background contrast.\n\
3. Numeric bounds: radius_px 0..24, font_scale 0.85..1.25, side_width_px 180..360, content_width_px 760..1400.\n\
4. density must be \"compact\", \"comfortable\", or \"spacious\".\n\
5. Only set copy_zh / copy_en entries the user explicitly asked to reword.\n\
6. settings.nav / settings.items use only known ids. nav: appearance, conversation, control, phone, language, feedback, about. items: theme, island, island_idle, custom_shell, voice, read_image, auto_approve, knowledge_sync, computer, browser, phone_qr, phone_channel, phone_node, phone_node_relax, phone_transcript, language, about_version, feedback. Hide with visible:false; reorder with order (lower first). Never hide every nav section; never hide custom_shell (recovery entry).\n\
7. Prefer customization (i.e. ~/.agent-doctor/custom/manifest.json) for basic look and feel: colors, radius, font scale, column widths, density, settings visibility/order, and copy.\n\
8. For advanced layout or styling beyond those fields, use the custom stylesheet ~/.agent-doctor/custom/user.css: add an optional \"user_css\" field to the returned JSON with the full updated CSS text (edit the supplied current_user_css, at most 128 KB; an empty string clears it; omit the field when not involved). Only target these stable selectors: [data-ad='app'], [data-ad='shell'], [data-ad='sidebar'], [data-ad='sessions'], [data-ad='resources'], [data-ad='main'], [data-ad='topbar'], [data-ad='messages'], [data-ad='message-user'], [data-ad='message-assistant'], [data-ad='bubble-user'], [data-ad='bubble-assistant'], [data-ad='composer'], [data-ad='composer-box'], [data-ad='composer-input'], [data-ad='settings'], [data-ad='settings-button']. Never hide [data-ad='settings-button'] or all of [data-ad='settings'] with display:none, and never load external resources (@import, url(http...)).\n\
9. When only user_css changes, return the current config unchanged as customization.\n\
10. Output ONLY JSON, with no commentary."
    }
}

fn merge_system_prompt(zh: bool) -> &'static str {
    if zh {
        "你是客户端升级时的界面定制合并助手。软件发布了新版本，部分默认外观/布局/设置页壳层与用户之前的定制发生了重叠。\n\
你会收到：上一版官方默认(baseline)、用户当前定制(user)、新版本官方默认(incoming)、冲突字段列表(conflicts)以及用户的历次定制意向(intents)。\n\
请结合用户的真实意向，把用户的定制合理合入新版本，输出严格的 JSON：\n\
{\"summary\": \"一句简短人话，说明保留了用户的哪些定制、采纳了新版本的哪些改进\", \"customization\": <合并后的完整 UiCustomization JSON>}\n\
规则：\n\
1. 优先尊重用户的历次定制意向（intents）和 user 中的选择（含 settings.nav / settings.items 的显隐与顺序）；\n\
2. 对用户没有反对的新版本改进（incoming），自然吸收进来；新版新增的已知 settings id 默认可见；\n\
3. 保证颜色对比度可读，数值在安全范围内（radius_px 0~24, side_width_px 180~360, content_width_px 760~1400, font_scale 0.85~1.25）；settings 只保留已知 id，且不能藏光全部 nav，也不能隐藏 custom_shell；\n\
4. 只输出 JSON，不要加其他文字。"
    } else {
        "You merge a user's UI customizations into a newly updated app version when defaults overlap (appearance, layout, and settings shell).\n\
You receive: previous official baseline, current user config, incoming new version defaults, conflict list, and the user's customization intent history.\n\
Output a single strict JSON object:\n\
{\"summary\": \"one plain sentence explaining what user customizations were kept and what new defaults were adopted\", \"customization\": <merged full UiCustomization JSON>}\n\
Rules:\n\
1. Respect the user's intent history and preferences first, including settings.nav / settings.items visibility and order.\n\
2. Adopt non-conflicting improvements from the incoming version; newly added known settings ids default to visible.\n\
3. Keep colors readable and numeric fields within safe bounds; keep only known settings ids; never hide every nav section or custom_shell.\n\
4. Output ONLY JSON."
    }
}

#[tauri::command]
pub async fn ui_custom_load_command(official: UiCustomization) -> Result<UiCustomState, String> {
    tauri::async_runtime::spawn_blocking(move || {
        load_and_reconcile(&default_ui_custom_dir(), &official)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn ui_custom_save_command(
    official: UiCustomization,
    next: UiCustomization,
    user_prompt: Option<String>,
    summary: Option<String>,
) -> Result<UiCustomState, String> {
    tauri::async_runtime::spawn_blocking(move || {
        save_customization(
            &default_ui_custom_dir(),
            &official,
            &next,
            user_prompt.as_deref(),
            summary.as_deref(),
        )
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn ui_custom_apply_prompt_command(
    official: UiCustomization,
    current: UiCustomization,
    prompt: String,
    locale: Option<String>,
) -> Result<AgentCustomizeResult, String> {
    tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<AgentCustomizeResult> {
        let trimmed = prompt.trim();
        if trimmed.is_empty() {
            anyhow::bail!("请先写一句你想怎么调整界面。");
        }
        let zh = locale.as_deref().unwrap_or("zh") != "en";
        let llm_config = agent_doctor_repair::default_llm_config_for(None, None, true)
            .map_err(|_| anyhow::anyhow!("还没有连上可用的模型服务，请先在首页或服务配置里接好模型，或直接用下方滑块调整。"))?;

        let root = default_ui_custom_dir();
        let intents = load_intents(&root);
        let recent_intents: Vec<_> = intents.iter().rev().take(5).collect();
        let user_msg = serde_json::json!({
            "current": current,
            "current_user_css": agent_doctor_core::ui_custom::read_user_css(&root),
            "recent_intents": recent_intents,
            "request": trimmed,
        })
        .to_string();

        let reply = agent_doctor_repair::complete_plain_text(
            &llm_config,
            customize_system_prompt(zh),
            &user_msg,
        )?;
        let json_str = extract_json_block(&reply);
        let parsed: AgentCustomizeResponse = serde_json::from_str(json_str)
            .map_err(|e| anyhow::anyhow!("助手返回的配置格式没对上（{e}），请换种说法再试一次。"))?;

        let sanitized = sanitize_customization(
            parsed.customization.as_ref().unwrap_or(&current),
        );
        let summary = if parsed.summary.trim().is_empty() {
            trimmed.to_string()
        } else {
            parsed.summary.trim().to_string()
        };
        let mut state = save_customization(
            &root,
            &official,
            &sanitized,
            Some(trimmed),
            Some(&summary),
        )?;
        if let Some(css) = parsed.user_css.as_deref() {
            // Snapshot + intent log happen inside save_user_css.
            state = agent_doctor_core::ui_custom::save_user_css(
                &root,
                &official,
                css,
                Some(trimmed),
            )?;
        }
        Ok(AgentCustomizeResult { state, summary })
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn ui_custom_agent_merge_command(
    locale: Option<String>,
) -> Result<PendingUiUpdate, String> {
    tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<PendingUiUpdate> {
        let root = default_ui_custom_dir();
        let pending_file = root.join("pending_update.json");
        let raw = std::fs::read_to_string(&pending_file)
            .map_err(|_| anyhow::anyhow!("当前没有待确认的界面更新冲突。"))?;
        let pending: PendingUiUpdate = serde_json::from_str(&raw)?;

        let zh = locale.as_deref().unwrap_or("zh") != "en";
        let llm_config =
            agent_doctor_repair::default_llm_config_for(None, None, true).map_err(|_| {
                anyhow::anyhow!(
                    "还没有连上可用的模型服务，你可以直接点「保留我的」或「换成新版默认」。"
                )
            })?;

        let intents = load_intents(&root);
        let user_msg = serde_json::json!({
            "baseline": pending.baseline,
            "user": pending.user,
            "incoming": pending.incoming,
            "conflicts": pending.conflicts,
            "intents": intents,
        })
        .to_string();

        let reply = agent_doctor_repair::complete_plain_text(
            &llm_config,
            merge_system_prompt(zh),
            &user_msg,
        )?;
        let json_str = extract_json_block(&reply);
        let parsed: AgentCustomizeResponse = serde_json::from_str(json_str)
            .map_err(|e| anyhow::anyhow!("助手合并结果解析失败（{e}），你的原定制已完整保留。"))?;

        let summary = if parsed.summary.trim().is_empty() {
            if zh {
                "已结合你的习惯合入新版本。".to_string()
            } else {
                "Merged your customizations with the new version.".to_string()
            }
        } else {
            parsed.summary.trim().to_string()
        };
        let draft = parsed
            .customization
            .clone()
            .ok_or_else(|| anyhow::anyhow!("助手没有返回合并后的配置，你的原定制已完整保留。"))?;
        store_agent_merge_draft(&root, &draft, &summary)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn ui_custom_resolve_update_command(choice: String) -> Result<UiCustomState, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let resolution = match choice.trim() {
            "keep_user" => UpdateResolution::KeepUser,
            "use_incoming" => UpdateResolution::UseIncoming,
            "apply_draft" => UpdateResolution::ApplyDraft,
            other => anyhow::bail!("未知的合并选择：{other}"),
        };
        resolve_pending_update(&default_ui_custom_dir(), resolution)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn ui_custom_undo_command(official: UiCustomization) -> Result<UiCustomState, String> {
    tauri::async_runtime::spawn_blocking(move || {
        undo_customization(&default_ui_custom_dir(), &official)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn ui_custom_reset_command(official: UiCustomization) -> Result<UiCustomState, String> {
    tauri::async_runtime::spawn_blocking(move || {
        reset_customization(&default_ui_custom_dir(), &official)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn ui_custom_save_user_css_command(
    official: UiCustomization,
    css: String,
    user_prompt: Option<String>,
) -> Result<UiCustomState, String> {
    tauri::async_runtime::spawn_blocking(move || {
        agent_doctor_core::ui_custom::save_user_css(
            &default_ui_custom_dir(),
            &official,
            &css,
            user_prompt.as_deref(),
        )
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn ui_custom_set_user_css_enabled_command(
    official: UiCustomization,
    enabled: bool,
) -> Result<UiCustomState, String> {
    tauri::async_runtime::spawn_blocking(move || {
        agent_doctor_core::ui_custom::set_user_css_enabled(
            &default_ui_custom_dir(),
            &official,
            enabled,
        )
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn ui_custom_clear_user_css_command(
    official: UiCustomization,
) -> Result<UiCustomState, String> {
    tauri::async_runtime::spawn_blocking(move || {
        agent_doctor_core::ui_custom::clear_user_css(&default_ui_custom_dir(), &official)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}
