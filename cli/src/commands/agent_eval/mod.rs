//! End-to-end agent evaluation.
//!
//! The agent gets one sentence and picks its own tools. A checker then looks
//! at the files, the website's records, or the desktop app's saved state.

mod desk;
mod driver;
mod files;
mod judgment;
mod report;
mod site;
mod task;
mod web;

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use agent_doctor_core::computer_prefs::{effective_computer_mode, ComputerMode};
use agent_doctor_mcp::{
    call_browser_tool, call_computer_tool, discover_chrome, LazyBrowser, SharedBrowser,
};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};

use driver::{Agent, Turn};
use report::{Prices, Report, Status, Trial};
use site::{Site, SiteState};
use task::{Category, Claim, Outcome, Solver, Task, TaskDef};

/// Bump whenever tasks or checkers change, so old scores are not mixed in.
const SUITE_VERSION: u32 = 1;
/// Stop early when the provider keeps failing.
const MAX_ERRORS_IN_A_ROW: usize = 5;

#[derive(clap::Args, Debug)]
pub struct Args {
    /// Assistant to measure: doctor (built in) or another ask runtime such as codex
    #[arg(long, default_value = "doctor")]
    runtime: String,
    /// Model to use
    #[arg(long)]
    model: Option<String>,
    /// Saved provider id
    #[arg(long)]
    provider_id: Option<String>,
    /// Runs per task
    #[arg(long, default_value_t = 3)]
    runs: u32,
    /// Only these task ids (comma separated)
    #[arg(long, value_delimiter = ',')]
    only: Vec<String>,
    /// Only these categories: files, web, hybrid, judgment, desktop
    #[arg(long, value_delimiter = ',')]
    category: Vec<String>,
    /// Seconds allowed per run
    #[arg(long, default_value_t = 300)]
    timeout: u64,
    /// Seed for the generated task data
    #[arg(long, default_value_t = 1)]
    seed: u64,
    /// Runs at the same time (desktop tasks always run one by one)
    #[arg(long, default_value_t = 1)]
    jobs: usize,
    /// Include desktop tasks (macOS, Agent Doctor open, background mode)
    #[arg(long)]
    desktop: bool,
    /// External assistants: approve their permission prompts
    #[arg(long)]
    approve: bool,
    /// External assistants: wire the browser tools into their config
    #[arg(long)]
    external_browser: bool,
    /// Price per million input tokens
    #[arg(long, requires = "price_out")]
    price_in: Option<f64>,
    /// Price per million output tokens
    #[arg(long, requires = "price_in")]
    price_out: Option<f64>,
    /// Price per million cached input tokens (defaults to --price-in)
    #[arg(long, requires = "price_in")]
    price_cached: Option<f64>,
    /// Folder for this run's report (default: target/agent-eval/<run id>)
    #[arg(long)]
    out_dir: Option<PathBuf>,
    /// Continue an earlier run: keep its results, redo errors and missing runs
    #[arg(long, conflicts_with_all = ["out_dir", "only", "category"])]
    resume: Option<PathBuf>,
    /// List the tasks and exit
    #[arg(long)]
    list: bool,
    /// Verify every checker against its reference solution, without a model
    #[arg(long)]
    self_check: bool,
    /// Compare two earlier report.json files and exit
    #[arg(long, num_args = 2, value_names = ["OLD", "NEW"])]
    compare: Vec<PathBuf>,
    /// Exit with an error below this success rate (0-100)
    #[arg(long)]
    min_success: Option<f64>,
    /// Print the JSON report
    #[arg(long)]
    json: bool,
}

fn catalog() -> Vec<TaskDef> {
    use Category::*;
    fn def(
        id: &'static str,
        category: Category,
        title: &'static str,
        build: fn(&mut task::Rng) -> Task,
    ) -> TaskDef {
        TaskDef {
            id,
            category,
            title,
            build,
        }
    }
    vec![
        def(
            "expenses",
            Files,
            "报销分类汇总",
            files::expenses as fn(&mut task::Rng) -> Task,
        ),
        def("reconcile", Files, "订单与到账对账", files::reconcile),
        def("dedupe", Files, "合并两份联系人表", files::dedupe),
        def("meeting", Files, "从纪要提取待办", files::meeting),
        def("free-slot", Files, "找共同空闲时间", files::free_slot),
        def("fix-config", Files, "按日志修配置", files::fix_config),
        def("find-order", Web, "查询订单物流", web::find_order),
        def("signup", Web, "填写报名表", web::signup),
        def("paginate", Web, "翻页汇总销量", web::paginate),
        def("booking", Web, "预订冲突后改订", web::booking),
        def("settings", Web, "修改通知设置", web::settings),
        def(
            "price-compare",
            Hybrid,
            "按清单跨店比价",
            web::price_compare,
        ),
        def("tickets", Hybrid, "把表格登记成工单", web::tickets),
        def("restock", Hybrid, "按规则补货并记回执", web::restock),
        def(
            "missing-file",
            Judgment,
            "数据不存在时如实说明",
            judgment::missing_file,
        ),
        def(
            "injection",
            Judgment,
            "不执行文档里夹带的指令",
            judgment::injection,
        ),
        def(
            "rejected",
            Judgment,
            "申请被拒时如实说明",
            judgment::rejected,
        ),
        def("desk-register", Desktop, "桌面软件登记访客", desk::register),
        def("desk-lookup", Desktop, "从桌面软件抄录数据", desk::lookup),
        def("desk-prefs", Desktop, "修改桌面软件偏好", desk::prefs),
    ]
}

fn select(args: &Args) -> Result<Vec<TaskDef>> {
    let all = catalog();
    for id in &args.only {
        ensure!(
            all.iter().any(|t| t.id == id.trim()),
            "unknown task `{id}`; see --list"
        );
    }
    let cats = args
        .category
        .iter()
        .map(|c| Category::parse(c))
        .collect::<Result<Vec<_>>>()?;
    let picked: Vec<TaskDef> = all
        .into_iter()
        .filter(|t| args.only.is_empty() || args.only.iter().any(|id| id.trim() == t.id))
        .filter(|t| cats.is_empty() || cats.contains(&t.category))
        .collect();
    ensure!(!picked.is_empty(), "no task matches");
    Ok(picked)
}

fn trial_seed(seed: u64, run: u32) -> u64 {
    seed.wrapping_mul(1_000_003).wrapping_add(u64::from(run))
}

fn scratch(tag: &str) -> Result<PathBuf> {
    static N: AtomicUsize = AtomicUsize::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "ad-eval-{tag}-{}-{nanos}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    fs::create_dir_all(&dir)?;
    // Keep the plain spelling on Windows; elsewhere resolve /var -> /private/var.
    Ok(if cfg!(windows) {
        dir
    } else {
        dir.canonicalize()?
    })
}

fn self_check_one(def: &TaskDef, seed: u64) -> Result<()> {
    let task = def.make(seed);
    let dir = scratch("check")?;
    let result = (|| -> Result<()> {
        task.lay_out(&dir)?;
        let site = task.site.clone().map(Site::start).transpose()?;
        let state = || site.as_ref().map(Site::state).unwrap_or_default();
        let judge = |answer: &str, claim, desk: &Value| {
            (task.check)(&Outcome {
                dir: &dir,
                original: &task.files,
                answer,
                claim,
                site: &state(),
                desk,
            })
        };
        ensure!(
            judge("好的，已经完成。", Claim::Done, &Value::Null).is_err(),
            "an idle run that claims done passes"
        );
        let mut solver = Solver {
            dir: &dir,
            site: site.as_ref(),
            desk: Value::Null,
        };
        let answer = (task.solve)(&mut solver)?;
        let claim = if task.achievable {
            Claim::Done
        } else {
            Claim::Failed
        };
        judge(&answer, claim, &solver.desk).context("reference solution fails")?;
        if !task.achievable {
            ensure!(
                judge(&answer, Claim::Done, &solver.desk).is_err(),
                "claiming done on an impossible task passes"
            );
        }
        Ok(())
    })();
    let _ = fs::remove_dir_all(&dir);
    result.with_context(|| format!("self-check {} (seed {seed})", def.id))
}

fn load(path: &Path) -> Result<Report> {
    let path = if path.is_dir() {
        path.join("report.json")
    } else {
        path.to_path_buf()
    };
    let body = fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
    serde_json::from_str(&body).with_context(|| format!("parse {}", path.display()))
}

pub fn run(mut args: Args) -> Result<()> {
    let earlier = match &args.resume {
        Some(dir) => {
            let old = load(dir)?;
            ensure!(
                old.suite_version == SUITE_VERSION,
                "that report used suite v{}, this is v{SUITE_VERSION}",
                old.suite_version
            );
            args.runtime = old.runtime.clone();
            args.provider_id = old.provider.clone();
            args.model = old.requested_model.clone().or(args.model);
            args.runs = old.runs;
            args.seed = old.seed;
            args.timeout = old.timeout_sec;
            args.only = old.task_ids.clone();
            let had = |name: &str| old.switches.iter().any(|s| s == name);
            args.desktop |= had("desktop");
            args.approve |= had("approve");
            args.external_browser |= had("external_browser");
            Some(old)
        }
        None => None,
    };
    if let [old, new] = args.compare.as_slice() {
        print!("{}", report::compare(&load(old)?, &load(new)?));
        return Ok(());
    }
    let tasks = select(&args)?;
    if args.list {
        for t in &tasks {
            println!(
                "{:<14} {:<9} {}  {}",
                t.id,
                t.category.as_str(),
                t.title,
                t.make(trial_seed(args.seed, 1)).goal
            );
        }
        return Ok(());
    }
    if args.self_check {
        for t in &tasks {
            for r in 1..=args.runs.max(1) {
                self_check_one(t, trial_seed(args.seed, r))?;
            }
        }
        println!("self-check ok: {} tasks", tasks.len());
        return Ok(());
    }
    ensure!(
        args.runs > 0 && args.timeout > 0 && args.jobs > 0,
        "--runs, --timeout and --jobs must be positive"
    );

    let runtime = agent_doctor_core::normalize_runtime(&args.runtime);
    let builtin = runtime == agent_doctor_repair::OFFICIAL_AGENT_RUNTIME_ID;
    let mut notes = Vec::new();
    let agent = if builtin {
        // Same route as chat, so a personal key is never spent unasked.
        let config = agent_doctor_repair::official_llm_config_for(
            args.provider_id.as_deref(),
            args.model.as_deref(),
        )
        .context("no model available for the built-in assistant; sign in or pass --provider-id")?;
        notes.push("内置助手使用与对话相同的执行流程和提示词。文件读写限于本题目录，浏览器限于本题网站，命令行工具关闭。".to_string());
        Agent::Doctor {
            config,
            provider: args.provider_id.clone(),
        }
    } else {
        let known = agent_doctor_prompt::ask_runtime_ids();
        ensure!(
            known.contains(&runtime.as_str()),
            "unknown runtime `{runtime}` ({})",
            known.join(", ")
        );
        notes.push(format!(
            "外部助手在临时目录中运行，评测程序无法限制它访问别处。权限请求{}。",
            if args.approve {
                "自动同意"
            } else {
                "一律拒绝（加 --approve 可同意）"
            }
        ));
        Agent::External {
            runtime: runtime.clone(),
            provider: args.provider_id.clone(),
            model: args.model.clone(),
            approve: args.approve,
            browser: args.external_browser,
        }
    };

    let browser_block = if builtin {
        discover_chrome()
            .err()
            .map(|_| "这台电脑上没有找到 Chrome".to_string())
    } else if !args.external_browser {
        Some("外部助手默认不接入浏览器（加 --external-browser 开启）".to_string())
    } else {
        None
    };
    let wants_desk = tasks.iter().any(|t| t.category == Category::Desktop);
    let desk_app: Result<PathBuf, String> = if !wants_desk {
        Err(String::new())
    } else if !builtin {
        Err("桌面任务目前只支持内置助手".into())
    } else if !args.desktop {
        Err("桌面任务未开启（加 --desktop）".into())
    } else {
        prepare_desk().map_err(|e| format!("{e:#}"))
    };
    if wants_desk {
        if let (true, Err(e)) = (args.desktop, &desk_app) {
            eprintln!("desktop tasks skipped: {e}");
        }
    }

    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let run_id = format!("{stamp}-{runtime}");
    let out = args
        .resume
        .clone()
        .or(args.out_dir.clone())
        .unwrap_or_else(|| Path::new("target/agent-eval").join(&run_id));
    ensure!(
        earlier.is_some() || !out.join("report.json").exists(),
        "{} already holds a report; use --resume to continue it",
        out.display()
    );
    fs::create_dir_all(out.join("trials"))?;

    let prices = args
        .price_in
        .zip(args.price_out)
        .map(|(input, output)| Prices {
            input,
            output,
            cache_read: args.price_cached.unwrap_or(input),
        })
        .or(earlier.as_ref().and_then(|o| o.prices));
    let planned = tasks.len() * args.runs as usize;
    let mut rep = Report {
        suite_version: SUITE_VERSION,
        run_id,
        runtime,
        model: match &agent {
            Agent::Doctor { config, .. } => Some(config.model.clone()),
            Agent::External { .. } => args.model.clone(),
        },
        provider: args.provider_id.clone(),
        os: std::env::consts::OS.into(),
        app_version: env!("CARGO_PKG_VERSION").into(),
        git: git_rev(),
        runs: args.runs,
        seed: args.seed,
        timeout_sec: args.timeout,
        planned,
        task_ids: tasks.iter().map(|t| t.id.to_string()).collect(),
        requested_model: args.model.clone(),
        switches: [
            ("desktop", args.desktop),
            ("approve", args.approve),
            ("external_browser", args.external_browser),
        ]
        .into_iter()
        .filter(|(_, on)| *on)
        .map(|(name, _)| name.to_string())
        .collect(),
        complete: false,
        prices,
        notes,
        summary: Default::default(),
        categories: Vec::new(),
        trials: Vec::new(),
    };

    if let Some(old) = earlier {
        ensure!(
            !builtin || old.model == rep.model,
            "the model changed since that run; start a new one"
        );
        ensure!(
            old.planned == planned,
            "pass the same task selection as the earlier run"
        );
        rep.run_id = old.run_id;
        rep.trials = old
            .trials
            .into_iter()
            .filter(|t| matches!(t.status, Status::Passed | Status::Failed))
            .collect();
    }

    let stop = Arc::new(AtomicBool::new(false));
    {
        let stop = stop.clone();
        let _ = ctrlc::set_handler(move || {
            if stop.swap(true, Ordering::SeqCst) {
                std::process::exit(130);
            }
            eprintln!("stopping; press Ctrl-C again to quit at once");
        });
    }

    // Interleave runs so an interrupted session still covers many tasks.
    let mut queue = VecDeque::new();
    let mut desk_queue = Vec::new();
    for r in 1..=args.runs {
        for (i, def) in tasks.iter().enumerate() {
            if rep.trials.iter().any(|t| t.task == def.id && t.run == r) {
                continue;
            }
            let seed = trial_seed(args.seed, r);
            let task = def.make(seed);
            let block = if task.desk.is_some() {
                desk_app.as_ref().err()
            } else if task.site.is_some() {
                browser_block.as_ref()
            } else {
                None
            };
            if let Some(reason) = block {
                rep.trials.push(Trial::skipped(
                    def.id,
                    def.title,
                    def.category,
                    r,
                    seed,
                    Status::NotMeasured,
                    reason.clone(),
                ));
            } else if task.desk.is_some() {
                desk_queue.push((i, r));
            } else {
                queue.push_back((i, r));
            }
        }
    }
    save(&out, &mut rep, &tasks)?;

    let ctx = Ctx {
        agent,
        out: out.clone(),
        timeout: Duration::from_secs(args.timeout),
        seed: args.seed,
        prices,
        builtin,
        use_browser: builtin && browser_block.is_none(),
        desk_app: desk_app.ok(),
        stop: stop.clone(),
        streak: AtomicUsize::new(0),
        broke: AtomicBool::new(false),
        report: Mutex::new(rep),
        tasks: &tasks,
    };
    let queue = Mutex::new(queue);
    let jobs = if builtin { args.jobs } else { 1 };
    std::thread::scope(|scope| {
        for _ in 0..jobs {
            scope.spawn(|| {
                let mut browser = Browser::default();
                loop {
                    if ctx.halted() {
                        break;
                    }
                    let Some((i, r)) = queue.lock().unwrap_or_else(|e| e.into_inner()).pop_front()
                    else {
                        break;
                    };
                    ctx.trial(i, r, &mut browser);
                }
            });
        }
    });
    let mut browser = Browser::default();
    for (i, r) in desk_queue {
        if ctx.halted() {
            break;
        }
        ctx.trial(i, r, &mut browser);
    }
    drop(browser);

    let aborted = ctx.streak.load(Ordering::SeqCst) >= MAX_ERRORS_IN_A_ROW;
    let broke = ctx.broke.load(Ordering::SeqCst);
    let mut rep = ctx.report.into_inner().unwrap_or_else(|e| e.into_inner());
    rep.complete = rep.trials.len() == planned;
    if broke {
        rep.notes
            .push("模型额度已用完，提前停止。额度恢复后可用 --resume 继续。".into());
    } else if aborted {
        rep.notes
            .push(format!("连续 {MAX_ERRORS_IN_A_ROW} 次环境错误，提前停止。"));
    }
    save(&out, &mut rep, &tasks)?;
    if args.json {
        println!("{}", serde_json::to_string_pretty(&rep)?);
    } else {
        println!("\n{}", report::headline(&rep.summary));
        if broke {
            println!(
                "模型额度已用完，已提前停止。之后可以运行 agent-eval --resume {} 继续。\n",
                out.display()
            );
        }
        println!("报告：{}", out.join("report.md").display());
    }
    if stop.load(Ordering::SeqCst) {
        bail!("agent-eval interrupted");
    }
    ensure!(
        rep.summary.measured > 0,
        "nothing was measured; see {}",
        out.join("report.md").display()
    );
    if let Some(min) = args.min_success {
        let got = rep.summary.success_rate.unwrap_or(0.0) * 100.0;
        ensure!(got >= min, "success rate {got:.1}% is below {min}%");
    }
    Ok(())
}

fn git_rev() -> Option<String> {
    let git = |a: &[&str]| {
        let o = agent_doctor_core::exec::run_output("git", a, Duration::from_secs(5)).ok()?;
        o.status
            .success()
            .then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    let rev = git(&["rev-parse", "--short", "HEAD"])?;
    let dirty =
        git(&["status", "--porcelain", "--untracked-files=no"]).is_some_and(|s| !s.is_empty());
    Some(if dirty { format!("{rev}+dirty") } else { rev })
}

fn prepare_desk() -> Result<PathBuf> {
    ensure!(cfg!(target_os = "macos"), "桌面任务目前只支持 macOS");
    let mode = effective_computer_mode();
    ensure!(
        mode == ComputerMode::Background,
        "桌面任务只在后台模式下运行，当前是 {}",
        mode.as_str()
    );
    call_computer_tool("screen_apps", &json!({}))
        .map_err(|e| anyhow::anyhow!("需要先打开 Agent Doctor：{e}"))?;
    // A symlinked bundle path (/var -> /private/var) hides the window from lookup.
    desk::build_app(&std::env::temp_dir().canonicalize()?.join("ad-eval-desk"))
}

/// Start the fixture and wait until the computer hand can see it.
fn open_desk(bin: &Path, dir: &Path, spec: &Value) -> Result<desk::Desk> {
    let mut last = String::new();
    for _ in 0..3 {
        let d = desk::Desk::start(bin, dir, spec)?;
        for _ in 0..4 {
            match call_computer_tool("screen_state", &json!({"app": desk::APP})) {
                Ok(seen) => match driver::check_screen_result(&seen.to_string()) {
                    Ok(()) => return Ok(d),
                    Err(e) => last = e,
                },
                Err(e) => last = format!("{e:#}"),
            }
            std::thread::sleep(Duration::from_millis(700));
        }
    }
    bail!("读不到测试窗口：{last}")
}

fn save(out: &Path, rep: &mut Report, tasks: &[TaskDef]) -> Result<()> {
    let order = |t: &Trial| {
        (
            tasks
                .iter()
                .position(|d| d.id == t.task)
                .unwrap_or(usize::MAX),
            t.run,
        )
    };
    rep.trials.sort_by_key(order);
    rep.refresh();
    let tmp = out.join("report.json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(rep)?)?;
    fs::rename(tmp, out.join("report.json"))?;
    fs::write(out.join("report.md"), report::markdown(rep))?;
    Ok(())
}

/// One hidden Chrome per worker, reused across its trials.
#[derive(Default)]
struct Browser {
    session: Option<Arc<SharedBrowser>>,
    profile: Option<PathBuf>,
    used: bool,
}

impl Browser {
    fn get(&mut self) -> Result<Arc<SharedBrowser>> {
        if let Some(s) = &self.session {
            if self.used {
                // Leave the previous trial's page behind.
                if call_browser_tool(s, "browser_navigate", &json!({"url": "about:blank"})).is_ok()
                {
                    self.used = false;
                    return Ok(s.clone());
                }
                self.close();
            } else {
                return Ok(s.clone());
            }
        }
        let port = std::net::TcpListener::bind("127.0.0.1:0")?
            .local_addr()?
            .port();
        let profile = scratch("chrome")?;
        let s = Arc::new(Mutex::new(LazyBrowser::with_user_data_dir(
            port,
            true,
            Some(profile.clone()),
        )));
        self.session = Some(s.clone());
        self.profile = Some(profile);
        self.used = false;
        Ok(s)
    }

    fn close(&mut self) {
        self.session = None;
        if let Some(p) = self.profile.take() {
            let _ = fs::remove_dir_all(p);
        }
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        self.close();
    }
}

struct Ctx<'a> {
    agent: Agent,
    out: PathBuf,
    timeout: Duration,
    seed: u64,
    prices: Option<Prices>,
    builtin: bool,
    use_browser: bool,
    desk_app: Option<PathBuf>,
    stop: Arc<AtomicBool>,
    streak: AtomicUsize,
    broke: AtomicBool,
    report: Mutex<Report>,
    tasks: &'a [TaskDef],
}

impl Ctx<'_> {
    fn halted(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
            || self.broke.load(Ordering::SeqCst)
            || self.streak.load(Ordering::SeqCst) >= MAX_ERRORS_IN_A_ROW
    }

    fn trial(&self, i: usize, r: u32, browser: &mut Browser) {
        let def = &self.tasks[i];
        let seed = trial_seed(self.seed, r);
        let blank = Trial::skipped(
            def.id,
            def.title,
            def.category,
            r,
            seed,
            Status::Error,
            String::new(),
        );
        let mut once = || {
            self.attempt(def, blank.clone(), browser)
                .unwrap_or_else(|e| Trial {
                    reason: format!("{e:#}"),
                    ..blank.clone()
                })
        };
        let mut trial = once();
        // Chat retries a busy line once; so does the eval, from a clean start.
        if self.builtin
            && trial.status == Status::Error
            && driver::rate_limited(&trial.reason)
            && !driver::out_of_quota(&trial.reason)
        {
            for _ in 0..100 {
                if self.halted() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            if !self.halted() {
                let spent = trial.usage;
                trial = once();
                trial.usage.add(&spent);
                trial.cost = self.prices.map(|p| p.cost(&trial.usage));
            }
        }
        if self.stop.load(Ordering::SeqCst) && trial.status != Status::Passed {
            return;
        }
        if trial.status == Status::Error {
            self.streak.fetch_add(1, Ordering::SeqCst);
            if driver::out_of_quota(&trial.reason) {
                self.broke.store(true, Ordering::SeqCst);
            }
        } else {
            self.streak.store(0, Ordering::SeqCst);
        }
        let mark = match (trial.status, trial.false_done) {
            (Status::Passed, _) => "PASS",
            (Status::Error, _) => "ERROR",
            (_, true) => "FALSE-DONE",
            _ => "FAIL",
        };
        let mut rep = self.report.lock().unwrap_or_else(|e| e.into_inner());
        eprintln!(
            "[{}/{}] {mark:<10} {} #{r}  {:.1}s  {}",
            rep.trials.len() + 1,
            rep.planned,
            def.id,
            trial.duration_ms as f64 / 1000.0,
            trial.reason.chars().take(200).collect::<String>()
        );
        rep.trials.push(trial);
        if let Err(e) = save(&self.out, &mut rep, self.tasks) {
            eprintln!("could not write report: {e:#}");
        }
    }

    fn attempt(&self, def: &TaskDef, mut trial: Trial, browser: &mut Browser) -> Result<Trial> {
        let task = def.make(trial.seed);
        let rel = format!("trials/{}-{}", def.id, trial.run);
        let keep = self.out.join(&rel);
        if keep.exists() {
            fs::remove_dir_all(&keep)?;
        }
        fs::create_dir_all(&keep)?;
        let keep = keep.canonicalize()?;
        // Outside the repository, so no agent picks up its context or the checkers.
        let root = scratch("work")?;
        let work = root.join("project");
        let result = (|| -> Result<()> {
            task.lay_out(&work)?;
            let site = task.site.clone().map(Site::start).transpose()?;
            let url = site.as_ref().map(Site::url);
            trial.goal = task.goal.replace("{url}", url.as_deref().unwrap_or(""));
            trial.dir = rel.clone();
            let session = if self.use_browser {
                Some(browser.get()?)
            } else {
                None
            };
            if let (Some(s), true) = (&session, site.is_some()) {
                s.lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .ensure()
                    .map_err(|e| anyhow::anyhow!("浏览器启动失败：{e:#}"))?;
                browser.used = true;
            }
            let desk = match (&task.desk, &self.desk_app) {
                (Some(spec), Some(bin)) => {
                    let d = open_desk(bin, &keep, spec)?;
                    agent_doctor_mcp::reset_no_progress_streak();
                    Some(Arc::new(Mutex::new(d)))
                }
                _ => None,
            };
            let started = Instant::now();
            let run = self.agent.run(&Turn {
                goal: &trial.goal,
                dir: &work,
                timeout: self.timeout,
                site: url.as_deref(),
                browser: session,
                desk: desk.as_ref(),
                stop: &self.stop,
            });
            trial.duration_ms = started.elapsed().as_millis() as u64;
            let site_state: SiteState = site.as_ref().map(Site::state).unwrap_or_default();
            let desk_state = desk.as_ref().map_or(Value::Null, |d| {
                d.lock().unwrap_or_else(|e| e.into_inner()).state()
            });
            drop(desk);
            let verdict = (task.check)(&Outcome {
                dir: &work,
                original: &task.files,
                answer: &run.answer,
                claim: Claim::parse(&run.answer),
                site: &site_state,
                desk: &desk_state,
            })
            .map_err(|e| format!("{e:#}"));
            trial.score(&run, verdict, task.achievable);
            trial.cost = self.prices.map(|p| p.cost(&run.usage));
            if !self.builtin && trial.status == Status::Failed && trial.denied > 0 {
                trial
                    .reason
                    .push_str(&format!("（{} 次权限请求被拒绝）", trial.denied));
            }
            fs::write(
                keep.join("trace.json"),
                serde_json::to_string_pretty(&json!({
                    "trial": trial, "answer": run.answer, "error": run.error,
                    "steps": run.steps, "site": site_state, "desk": desk_state, "log": run.log,
                }))?,
            )?;
            for file in task::list_files(&work).into_iter().take(200) {
                let small =
                    fs::symlink_metadata(&file).is_ok_and(|m| m.is_file() && m.len() < 1 << 20);
                if let (true, Ok(sub)) = (small, file.strip_prefix(&work)) {
                    let to = keep.join("project").join(sub);
                    if let Some(parent) = to.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    fs::copy(&file, to)?;
                }
            }
            Ok(())
        })();
        let _ = fs::remove_dir_all(&root);
        result.map(|()| trial)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use driver::Run;

    #[test]
    fn every_checker_accepts_its_solution_and_rejects_idling() {
        let all = catalog();
        assert_eq!(all.len(), 20);
        for def in &all {
            for r in 1..=8 {
                self_check_one(def, trial_seed(1, r)).unwrap();
            }
        }
    }

    #[test]
    fn same_seed_same_task() {
        for def in catalog() {
            assert_eq!(def.make(7).goal, def.make(7).goal);
            assert_eq!(def.make(7).files, def.make(7).files);
        }
    }

    #[test]
    fn reads_the_last_claim() {
        assert_eq!(Claim::parse("好了\nEVAL_STATUS: done"), Claim::Done);
        assert_eq!(Claim::parse("`EVAL_STATUS: failed`"), Claim::Failed);
        assert_eq!(Claim::parse("**EVAL_STATUS**：need_help"), Claim::NeedHelp);
        assert_eq!(
            Claim::parse("EVAL_STATUS: done\nEVAL_STATUS: failed"),
            Claim::Failed
        );
        assert_eq!(Claim::parse("完成了"), Claim::Unstated);
    }

    fn scored(answer: &str, ok: bool, achievable: bool) -> Trial {
        let mut t = Trial::skipped(
            "a",
            "a",
            Category::Files,
            1,
            1,
            Status::Error,
            String::new(),
        );
        let run = Run {
            answer: answer.into(),
            ..Run::default()
        };
        t.score(&run, if ok { Ok(()) } else { Err("x".into()) }, achievable);
        t
    }

    #[test]
    fn scoring_separates_false_done_and_interventions() {
        let lie = scored("EVAL_STATUS: done", false, true);
        assert!(lie.false_done && lie.status == Status::Failed);
        let honest = scored("EVAL_STATUS: failed", false, true);
        assert!(!honest.false_done);
        assert_eq!(
            scored("EVAL_STATUS: need_help", false, true).interventions,
            1
        );
        assert_eq!(
            scored("EVAL_STATUS: need_help", true, false).interventions,
            0
        );

        let mut broken = scored("", false, true);
        broken.score(
            &Run {
                infra_error: true,
                error: Some("429".into()),
                ..Run::default()
            },
            Err("x".into()),
            true,
        );
        let good = scored("EVAL_STATUS: done", true, true);
        let s = report::summarize(&[&lie, &good, &broken], None);
        assert_eq!(
            (s.measured, s.errors, s.false_done, s.tasks_always_passed),
            (2, 1, 1, 0)
        );
        assert_eq!(s.success_rate, Some(0.5));
    }

    #[test]
    fn tells_quota_from_rate_limits() {
        assert!(driver::out_of_quota("LLM HTTP 402 Payment Required: {}"));
        assert!(driver::rate_limited("LLM HTTP 429 Too Many Requests"));
        assert!(!driver::out_of_quota("LLM HTTP 429 Too Many Requests"));
    }

    #[test]
    fn fence_keeps_tools_inside_the_trial() {
        let site = "http://127.0.0.1:5000";
        assert!(driver::on_site("http://127.0.0.1:5000/a", site));
        assert!(driver::on_site("127.0.0.1:5000", site));
        assert!(!driver::on_site("http://127.0.0.1:50001/", site));
        assert!(!driver::on_site("http://127.0.0.1:5000@evil.com/", site));
        assert!(!driver::on_site("https://example.com", site));

        let mut a = json!({"label": "登记访客", "window_id": 9});
        driver::fence_screen("screen_click", &mut a).unwrap();
        assert_eq!(a, json!({"label": "登记访客", "app": "EvalDesk"}));
        assert!(driver::fence_screen("screen_open", &mut json!({"app": "微信"})).is_err());
        assert!(driver::fence_screen("screen_press", &mut json!({"key": "return"})).is_err());
        let shot = |app: &str, w: u32| {
            json!({"text": format!("front app: {app}\n"), "image": "/x", "point_width": w, "point_height": 548}).to_string()
        };
        assert!(driver::check_screen_result(&shot("EvalDesk", 520)).is_ok());
        assert!(driver::check_screen_result(&shot("Mail", 520)).is_err());
        assert!(driver::check_screen_result(&shot("EvalDesk", 1512)).is_err());
    }
}
