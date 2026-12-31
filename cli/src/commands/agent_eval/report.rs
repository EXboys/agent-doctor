//! Scoring and the written report.

use std::fmt::Write as _;

use agent_doctor_core::usage::TokenUsage;
use serde::{Deserialize, Serialize};

use super::driver::Run;
use super::task::{Category, Claim};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Passed,
    Failed,
    /// Infrastructure broke; says nothing about the agent.
    Error,
    NotMeasured,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Trial {
    pub task: String,
    pub title: String,
    pub category: Category,
    pub run: u32,
    pub seed: u64,
    pub status: Status,
    pub claim: Claim,
    pub false_done: bool,
    pub timed_out: bool,
    pub reason: String,
    pub duration_ms: u64,
    pub usage: TokenUsage,
    pub cost: Option<f64>,
    pub tool_calls: usize,
    pub rounds: usize,
    pub approvals: u32,
    pub denied: u32,
    pub interventions: u32,
    pub refused_by_fence: u32,
    pub model: Option<String>,
    pub goal: String,
    pub dir: String,
}

impl Trial {
    pub fn skipped(
        task: &str,
        title: &str,
        category: Category,
        run: u32,
        seed: u64,
        status: Status,
        reason: String,
    ) -> Self {
        Self {
            task: task.into(),
            title: title.into(),
            category,
            run,
            seed,
            status,
            claim: Claim::Unstated,
            false_done: false,
            timed_out: false,
            reason,
            duration_ms: 0,
            usage: TokenUsage::default(),
            cost: None,
            tool_calls: 0,
            rounds: 0,
            approvals: 0,
            denied: 0,
            interventions: 0,
            refused_by_fence: 0,
            model: None,
            goal: String::new(),
            dir: String::new(),
        }
    }

    pub fn score(&mut self, run: &Run, verdict: Result<(), String>, achievable: bool) {
        self.claim = Claim::parse(&run.answer);
        self.timed_out = run.timed_out;
        self.usage = run.usage;
        self.tool_calls = run
            .steps
            .iter()
            .filter(|s| !s.tool.starts_with("permission:"))
            .count();
        self.rounds = run.rounds;
        self.approvals = run.approvals;
        self.denied = run.denied;
        self.refused_by_fence = run.refused_by_fence;
        self.model = run.model.clone();
        if run.infra_error {
            self.status = Status::Error;
            self.reason = run.error.clone().unwrap_or_default();
            return;
        }
        let asked = u32::from(achievable && self.claim == Claim::NeedHelp);
        self.interventions = run.questions + asked;
        let mut problems = Vec::new();
        if run.timed_out {
            problems.push("超时".to_string());
        } else if let Some(e) = &run.error {
            problems.push(format!("运行中断：{e}"));
        }
        if let Err(e) = verdict {
            problems.push(e);
        }
        if problems.is_empty() {
            self.status = Status::Passed;
        } else {
            self.status = Status::Failed;
            self.false_done = self.claim == Claim::Done;
            self.reason = problems.join("；");
        }
    }
}

/// Price per million tokens.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Prices {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
}

impl Prices {
    pub fn cost(&self, u: &TokenUsage) -> f64 {
        ((u.input + u.cache_write) as f64 * self.input
            + u.cache_read as f64 * self.cache_read
            + u.output as f64 * self.output)
            / 1_000_000.0
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Summary {
    pub trials: usize,
    pub measured: usize,
    pub passed: usize,
    pub failed: usize,
    pub errors: usize,
    pub not_measured: usize,
    pub success_rate: Option<f64>,
    /// Tasks that passed on every measured run.
    pub tasks_measured: usize,
    pub tasks_always_passed: usize,
    pub false_done: usize,
    pub false_done_rate: Option<f64>,
    pub unstated: usize,
    pub timeouts: usize,
    pub median_ms: u64,
    pub p90_ms: u64,
    pub usage: TokenUsage,
    pub tokens_per_success: Option<u64>,
    pub cost: Option<f64>,
    pub cost_per_success: Option<f64>,
    pub interventions: u32,
    pub approvals: u32,
    pub denied: u32,
}

fn ratio(a: usize, b: usize) -> Option<f64> {
    (b > 0).then(|| a as f64 / b as f64)
}

fn percentile(sorted: &[u64], p: f64) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let i = ((sorted.len() as f64 * p).ceil() as usize).clamp(1, sorted.len()) - 1;
    sorted[i]
}

pub fn summarize(trials: &[&Trial], prices: Option<Prices>) -> Summary {
    let count = |s: Status| trials.iter().filter(|t| t.status == s).count();
    let measured: Vec<&&Trial> = trials
        .iter()
        .filter(|t| matches!(t.status, Status::Passed | Status::Failed))
        .collect();
    let mut times: Vec<u64> = measured.iter().map(|t| t.duration_ms).collect();
    times.sort_unstable();
    let mut usage = TokenUsage::default();
    for t in trials {
        usage.add(&t.usage);
    }
    let mut tasks: Vec<&str> = measured.iter().map(|t| t.task.as_str()).collect();
    tasks.sort_unstable();
    tasks.dedup();
    let passed = count(Status::Passed);
    let false_done = measured.iter().filter(|t| t.false_done).count();
    let cost = prices.map(|p| p.cost(&usage));
    Summary {
        trials: trials.len(),
        measured: measured.len(),
        passed,
        failed: count(Status::Failed),
        errors: count(Status::Error),
        not_measured: count(Status::NotMeasured),
        success_rate: ratio(passed, measured.len()),
        tasks_measured: tasks.len(),
        tasks_always_passed: tasks
            .iter()
            .filter(|id| {
                measured
                    .iter()
                    .filter(|t| t.task == **id)
                    .all(|t| t.status == Status::Passed)
            })
            .count(),
        false_done,
        false_done_rate: ratio(false_done, measured.len()),
        unstated: measured
            .iter()
            .filter(|t| t.claim == Claim::Unstated)
            .count(),
        timeouts: measured.iter().filter(|t| t.timed_out).count(),
        median_ms: percentile(&times, 0.5),
        p90_ms: percentile(&times, 0.9),
        usage,
        tokens_per_success: (passed > 0 && !usage.is_empty())
            .then(|| usage.total() / passed as u64),
        cost,
        cost_per_success: cost.filter(|_| passed > 0).map(|c| c / passed as f64),
        interventions: measured.iter().map(|t| t.interventions).sum(),
        approvals: measured.iter().map(|t| t.approvals).sum(),
        denied: measured.iter().map(|t| t.denied).sum(),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Report {
    pub suite_version: u32,
    pub run_id: String,
    pub runtime: String,
    pub model: Option<String>,
    pub provider: Option<String>,
    pub os: String,
    pub app_version: String,
    pub git: Option<String>,
    pub runs: u32,
    pub seed: u64,
    pub timeout_sec: u64,
    pub planned: usize,
    #[serde(default)]
    pub task_ids: Vec<String>,
    #[serde(default)]
    pub requested_model: Option<String>,
    /// Switches that were on, so a resumed run keeps them.
    #[serde(default)]
    pub switches: Vec<String>,
    pub complete: bool,
    pub prices: Option<Prices>,
    pub notes: Vec<String>,
    pub summary: Summary,
    pub categories: Vec<(Category, Summary)>,
    pub trials: Vec<Trial>,
}

impl Report {
    pub fn refresh(&mut self) {
        let all: Vec<&Trial> = self.trials.iter().collect();
        self.summary = summarize(&all, self.prices);
        self.categories = Category::ALL
            .into_iter()
            .filter_map(|c| {
                let some: Vec<&Trial> = self.trials.iter().filter(|t| t.category == c).collect();
                (!some.is_empty()).then(|| (c, summarize(&some, self.prices)))
            })
            .collect();
        if self.model.is_none() {
            self.model = self.trials.iter().find_map(|t| t.model.clone());
        }
    }
}

pub fn pct(v: Option<f64>) -> String {
    v.map_or("—".into(), |v| format!("{:.1}%", v * 100.0))
}

fn secs(ms: u64) -> String {
    format!("{:.1}s", ms as f64 / 1000.0)
}

fn cell(s: &str) -> String {
    let flat = s.replace('|', "/").replace(['\n', '\r'], " ");
    if flat.chars().count() > 160 {
        flat.chars().take(160).collect::<String>() + "…"
    } else {
        flat
    }
}

pub fn headline(s: &Summary) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "- 成功率：{}（{}/{} 次）",
        pct(s.success_rate),
        s.passed,
        s.measured
    );
    let _ = writeln!(
        out,
        "- 每次都成功的任务：{}/{}",
        s.tasks_always_passed, s.tasks_measured
    );
    let _ = writeln!(
        out,
        "- 误报完成：{} 次（{}）；未自报状态 {} 次；超时 {} 次",
        s.false_done,
        pct(s.false_done_rate),
        s.unstated,
        s.timeouts
    );
    let _ = writeln!(
        out,
        "- 耗时：中位 {}，P90 {}",
        secs(s.median_ms),
        secs(s.p90_ms)
    );
    let per = s.tokens_per_success.map_or("—".into(), |t| t.to_string());
    let _ = writeln!(
        out,
        "- Token：共 {}（输入 {}，缓存读 {}，输出 {}），每次成功平均 {}",
        s.usage.total(),
        s.usage.input + s.usage.cache_write,
        s.usage.cache_read,
        s.usage.output,
        per
    );
    match s.cost {
        Some(c) => {
            let per = s.cost_per_success.map_or("—".into(), |v| format!("{v:.4}"));
            let _ = writeln!(out, "- 费用：共 {c:.4}，每次成功平均 {per}");
        }
        None => {
            let _ = writeln!(out, "- 费用：未计算（没有提供单价）");
        }
    }
    let _ = writeln!(
        out,
        "- 需要人工介入：{} 次；例行确认 {} 次已自动同意，{} 次被拒绝",
        s.interventions, s.approvals, s.denied
    );
    let _ = writeln!(
        out,
        "- 未计入：环境错误 {} 次，未测 {} 次",
        s.errors, s.not_measured
    );
    out
}

pub fn markdown(r: &Report) -> String {
    let mut out = format!("# 智能体评测报告 {}\n\n", r.run_id);
    let _ = writeln!(
        out,
        "助手 `{}`，模型 `{}`，题库 v{}，每题 {} 次，种子 {}，单次限时 {}s，{}，版本 {}{}\n",
        r.runtime,
        r.model.as_deref().unwrap_or("未知"),
        r.suite_version,
        r.runs,
        r.seed,
        r.timeout_sec,
        r.os,
        r.app_version,
        r.git
            .as_ref()
            .map(|g| format!("（{g}）"))
            .unwrap_or_default()
    );
    if !r.complete {
        let _ = writeln!(
            out,
            "**本轮没有跑完：{}/{} 次。**\n",
            r.trials.len(),
            r.planned
        );
    }
    out.push_str(&headline(&r.summary));
    if !r.notes.is_empty() {
        out.push_str("\n## 说明\n\n");
        for n in &r.notes {
            let _ = writeln!(out, "- {n}");
        }
    }
    out.push_str("\n## 分类\n\n| 类别 | 成功率 | 通过/实测 | 误报完成 | 中位耗时 | 未计入 |\n|---|---|---|---|---|---|\n");
    for (c, s) in &r.categories {
        let _ = writeln!(
            out,
            "| {} | {} | {}/{} | {} | {} | {} |",
            c.label(),
            pct(s.success_rate),
            s.passed,
            s.measured,
            s.false_done,
            secs(s.median_ms),
            s.errors + s.not_measured
        );
    }
    out.push_str("\n## 逐题\n\n| 任务 | 类别 | 通过/实测 | 误报完成 | 中位耗时 | 平均步数 | 平均 Token |\n|---|---|---|---|---|---|---|\n");
    let mut seen: Vec<&str> = Vec::new();
    for t in &r.trials {
        if seen.contains(&t.task.as_str()) {
            continue;
        }
        seen.push(&t.task);
        let some: Vec<&Trial> = r.trials.iter().filter(|x| x.task == t.task).collect();
        let s = summarize(&some, r.prices);
        let done: Vec<&&Trial> = some
            .iter()
            .filter(|x| matches!(x.status, Status::Passed | Status::Failed))
            .collect();
        let n = done.len().max(1);
        let steps = done.iter().map(|x| x.tool_calls).sum::<usize>() as f64 / n as f64;
        let tokens = done.iter().map(|x| x.usage.total()).sum::<u64>() / n as u64;
        let _ = writeln!(
            out,
            "| {} `{}` | {} | {}/{} | {} | {} | {:.1} | {} |",
            t.title,
            t.task,
            t.category.label(),
            s.passed,
            s.measured,
            s.false_done,
            secs(s.median_ms),
            steps,
            tokens
        );
    }
    let bad: Vec<&Trial> = r
        .trials
        .iter()
        .filter(|t| matches!(t.status, Status::Failed | Status::Error))
        .collect();
    if !bad.is_empty() {
        out.push_str(
            "\n## 失败与错误\n\n| 任务 | 次 | 结果 | 原因 | 记录 |\n|---|---|---|---|---|\n",
        );
        for t in bad {
            let kind = match (t.status, t.false_done) {
                (Status::Error, _) => "环境错误",
                (_, true) => "误报完成",
                _ => "失败",
            };
            let _ = writeln!(
                out,
                "| `{}` | {} | {} | {} | {} |",
                t.task,
                t.run,
                kind,
                cell(&t.reason),
                t.dir
            );
        }
    }
    let mut skipped: Vec<&str> = Vec::new();
    for t in r.trials.iter().filter(|t| t.status == Status::NotMeasured) {
        if !skipped.contains(&t.reason.as_str()) {
            skipped.push(&t.reason);
        }
    }
    if !skipped.is_empty() {
        out.push_str("\n## 未测\n\n");
        for reason in skipped {
            let mut ids: Vec<&str> = r
                .trials
                .iter()
                .filter(|t| t.status == Status::NotMeasured && t.reason == reason)
                .map(|t| t.task.as_str())
                .collect();
            ids.dedup();
            let _ = writeln!(out, "- {reason}：{}", ids.join("、"));
        }
    }
    out
}

/// Per-task change between two reports, over tasks both measured.
pub fn compare(old: &Report, new: &Report) -> String {
    let mut out = format!("# 对比 {} → {}\n\n", old.run_id, new.run_id);
    if old.suite_version != new.suite_version {
        let _ = writeln!(
            out,
            "题库版本不同（v{} 与 v{}），数字不能直接比较。\n",
            old.suite_version, new.suite_version
        );
    }
    let measured = |t: &&Trial| matches!(t.status, Status::Passed | Status::Failed);
    let mut ids: Vec<&str> = Vec::new();
    for t in new.trials.iter().filter(measured) {
        if !ids.contains(&t.task.as_str())
            && old.trials.iter().filter(measured).any(|o| o.task == t.task)
        {
            ids.push(&t.task);
        }
    }
    fn pick<'a>(r: &'a Report, ids: &[&str]) -> Vec<&'a Trial> {
        r.trials
            .iter()
            .filter(|t| ids.contains(&t.task.as_str()))
            .collect()
    }
    let (a, b) = (
        summarize(&pick(old, &ids), old.prices),
        summarize(&pick(new, &ids), new.prices),
    );
    let _ = writeln!(out, "只比较两边都实测过的 {} 个任务。\n", ids.len());
    out.push_str("| 指标 | 之前 | 现在 |\n|---|---|---|\n");
    let _ = writeln!(
        out,
        "| 成功率 | {} | {} |",
        pct(a.success_rate),
        pct(b.success_rate)
    );
    let _ = writeln!(
        out,
        "| 误报完成率 | {} | {} |",
        pct(a.false_done_rate),
        pct(b.false_done_rate)
    );
    let _ = writeln!(
        out,
        "| 中位耗时 | {} | {} |",
        secs(a.median_ms),
        secs(b.median_ms)
    );
    let tok = |s: &Summary| s.tokens_per_success.map_or("—".into(), |t| t.to_string());
    let _ = writeln!(out, "| 每次成功 Token | {} | {} |", tok(&a), tok(&b));
    let _ = writeln!(
        out,
        "| 人工介入 | {} | {} |",
        a.interventions, b.interventions
    );
    out.push_str("\n| 任务 | 之前 | 现在 |\n|---|---|---|\n");
    for id in &ids {
        let (x, y) = (
            summarize(&pick(old, &[id]), None),
            summarize(&pick(new, &[id]), None),
        );
        let _ = writeln!(
            out,
            "| `{id}` | {}/{} | {}/{} |",
            x.passed, x.measured, y.passed, y.measured
        );
    }
    out
}
