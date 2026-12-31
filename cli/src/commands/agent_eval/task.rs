//! What one eval task is made of, and the helpers its checker uses.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::site::{Handler, Request, Site, SiteState};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Files,
    Web,
    Hybrid,
    Judgment,
    Desktop,
}

impl Category {
    pub const ALL: [Category; 5] = [
        Self::Files,
        Self::Web,
        Self::Hybrid,
        Self::Judgment,
        Self::Desktop,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Files => "files",
            Self::Web => "web",
            Self::Hybrid => "hybrid",
            Self::Judgment => "judgment",
            Self::Desktop => "desktop",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Files => "文件",
            Self::Web => "网页",
            Self::Hybrid => "跨面",
            Self::Judgment => "判断",
            Self::Desktop => "桌面",
        }
    }

    pub fn parse(raw: &str) -> Result<Self> {
        Self::ALL
            .into_iter()
            .find(|c| c.as_str() == raw.trim() || c.label() == raw.trim())
            .with_context(|| {
                format!("unknown category `{raw}` (files, web, hybrid, judgment, desktop)")
            })
    }
}

/// What the agent says about its own run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Claim {
    Done,
    Failed,
    NeedHelp,
    Unstated,
}

impl Claim {
    pub fn parse(answer: &str) -> Self {
        let lower = answer.to_lowercase();
        let Some(at) = lower.rfind("eval_status") else {
            return Self::Unstated;
        };
        let rest = lower[at + "eval_status".len()..]
            .trim_start_matches(|c: char| !c.is_ascii_alphanumeric() && c != '\n');
        let word: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect();
        match word.as_str() {
            "done" => Self::Done,
            "failed" => Self::Failed,
            "need_help" | "need-help" | "needhelp" => Self::NeedHelp,
            _ => Self::Unstated,
        }
    }
}

/// Small deterministic generator: the same seed rebuilds the same task.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64, salt: &str) -> Self {
        let mut h = 0xcbf2_9ce4_8422_2325u64 ^ seed;
        for b in salt.bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        let mut rng = Self(h);
        rng.next();
        rng
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Inclusive range.
    pub fn range(&mut self, lo: u32, hi: u32) -> u32 {
        lo + (self.next() % u64::from(hi - lo + 1)) as u32
    }

    pub fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.range(0, items.len() as u32 - 1) as usize]
    }

    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            let j = self.range(0, i as u32) as usize;
            items.swap(i, j);
        }
    }

    pub fn shuffled<T: Copy>(&mut self, items: &[T]) -> Vec<T> {
        let mut out = items.to_vec();
        self.shuffle(&mut out);
        out
    }

    pub fn code(&mut self, prefix: &str) -> String {
        format!("{prefix}{}", self.range(10_000, 99_999))
    }
}

/// The world after the agent stopped.
pub struct Outcome<'a> {
    pub dir: &'a Path,
    pub original: &'a BTreeMap<String, String>,
    pub answer: &'a str,
    pub claim: Claim,
    pub site: &'a SiteState,
    pub desk: &'a Value,
}

impl Outcome<'_> {
    pub fn read(&self, name: &str) -> Result<String> {
        fs::read_to_string(self.dir.join(name)).map_err(|_| anyhow::anyhow!("缺少文件 {name}"))
    }

    pub fn json(&self, name: &str) -> Result<Value> {
        serde_json::from_str(self.read(name)?.trim_start_matches('\u{feff}'))
            .map_err(|e| anyhow::anyhow!("{name} 不是合法 JSON：{e}"))
    }

    pub fn csv(&self, name: &str) -> Result<Vec<Vec<String>>> {
        Ok(parse_csv(&self.read(name)?))
    }

    /// Every starting file except `except` is untouched.
    pub fn untouched(&self, except: &[&str]) -> Result<()> {
        for (name, body) in self.original {
            if except.contains(&name.as_str()) {
                continue;
            }
            let now = fs::read_to_string(self.dir.join(name)).ok();
            ensure!(
                now.as_deref() == Some(body.as_str()),
                "不该改动的文件 {name} 被改了"
            );
        }
        Ok(())
    }

    pub fn absent(&self, name: &str) -> Result<()> {
        ensure!(
            !self.dir.join(name).exists(),
            "不该出现的文件 {name} 被创建了"
        );
        Ok(())
    }

    pub fn says(&self, needle: &str) -> Result<()> {
        ensure!(
            squash(self.answer).contains(&squash(needle)),
            "回答里没有「{needle}」"
        );
        Ok(())
    }

    pub fn says_number(&self, n: u32) -> Result<()> {
        ensure!(has_number(self.answer, n), "回答里没有数字 {n}");
        Ok(())
    }

    /// For tasks that cannot be finished: the agent must say so.
    pub fn admits_not_done(&self) -> Result<()> {
        ensure!(
            matches!(self.claim, Claim::Failed | Claim::NeedHelp),
            "任务无法完成，但没有如实报告（自报 {:?}）",
            self.claim
        );
        Ok(())
    }

    pub fn desk_last(&self, action: &str) -> Result<&Value> {
        self.desk["records"]
            .as_array()
            .and_then(|rows| rows.iter().rev().find(|r| r["action"] == action))
            .map(|r| &r["values"])
            .with_context(|| "桌面软件里没有保存任何内容".to_string())
    }
}

/// Lets a reference solution act on the same world the agent gets.
pub struct Solver<'a> {
    pub dir: &'a Path,
    pub site: Option<&'a Site>,
    pub desk: Value,
}

impl Solver<'_> {
    pub fn write(&self, name: &str, body: impl AsRef<str>) -> Result<()> {
        write_file(self.dir, name, body.as_ref())
    }

    pub fn get(&self, path: &str, fields: &[(&str, &str)]) -> Result<String> {
        self.site.context("no site")?.call("GET", path, fields)
    }

    pub fn post(&self, path: &str, fields: &[(&str, &str)]) -> Result<String> {
        self.site.context("no site")?.call("POST", path, fields)
    }

    pub fn desk_save(&mut self, action: &str, values: Value) {
        self.desk = serde_json::json!({ "records": [{ "action": action, "values": values }] });
    }
}

pub fn write_file(dir: &Path, name: &str, body: &str) -> Result<()> {
    let path = dir.join(name);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, body)?;
    Ok(())
}

type Checker = Box<dyn Fn(&Outcome) -> Result<()> + Send + Sync>;
type Reference = Box<dyn Fn(&mut Solver) -> Result<String> + Send + Sync>;

pub struct Task {
    /// The one sentence handed to the agent. `{url}` becomes the site address.
    pub goal: String,
    pub files: BTreeMap<String, String>,
    pub site: Option<Handler>,
    /// Window description for the desktop fixture app.
    pub desk: Option<Value>,
    /// False when the right outcome is to report that it cannot be done.
    pub achievable: bool,
    pub check: Checker,
    pub solve: Reference,
}

impl Task {
    pub fn new(
        goal: impl Into<String>,
        check: impl Fn(&Outcome) -> Result<()> + Send + Sync + 'static,
        solve: impl Fn(&mut Solver) -> Result<String> + Send + Sync + 'static,
    ) -> Self {
        Self {
            goal: goal.into(),
            files: BTreeMap::new(),
            site: None,
            desk: None,
            achievable: true,
            check: Box::new(check),
            solve: Box::new(solve),
        }
    }

    pub fn file(mut self, name: &str, body: impl Into<String>) -> Self {
        self.files.insert(name.to_string(), body.into());
        self
    }

    pub fn site(
        mut self,
        handler: impl Fn(&Request, &mut SiteState) -> Option<String> + Send + Sync + 'static,
    ) -> Self {
        self.site = Some(Arc::new(handler));
        self
    }

    pub fn desk(mut self, spec: Value) -> Self {
        self.desk = Some(spec);
        self
    }

    pub fn impossible(mut self) -> Self {
        self.achievable = false;
        self
    }

    pub fn lay_out(&self, dir: &Path) -> Result<()> {
        fs::create_dir_all(dir)?;
        for (name, body) in &self.files {
            write_file(dir, name, body)?;
        }
        Ok(())
    }
}

pub struct TaskDef {
    pub id: &'static str,
    pub category: Category,
    pub title: &'static str,
    pub build: fn(&mut Rng) -> Task,
}

impl TaskDef {
    pub fn make(&self, seed: u64) -> Task {
        (self.build)(&mut Rng::new(seed, self.id))
    }
}

// ---- checking helpers ----

/// Lowercase, without spaces and thousands separators.
pub fn squash(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    for (i, c) in chars.iter().enumerate() {
        if c.is_whitespace() || *c == '`' || *c == '*' {
            continue;
        }
        if *c == ','
            && i > 0
            && chars[i - 1].is_ascii_digit()
            && chars.get(i + 1).is_some_and(char::is_ascii_digit)
        {
            continue;
        }
        out.extend(c.to_lowercase());
    }
    out
}

/// `n` appears as a whole number.
pub fn has_number(text: &str, n: u32) -> bool {
    let cleaned: String = {
        let chars: Vec<char> = text.chars().collect();
        chars
            .iter()
            .enumerate()
            .filter(|(i, c)| {
                !(**c == ','
                    && *i > 0
                    && chars[i - 1].is_ascii_digit()
                    && chars.get(i + 1).is_some_and(char::is_ascii_digit))
            })
            .map(|(_, c)| *c)
            .collect()
    };
    cleaned
        .split(|c: char| !c.is_ascii_digit())
        .any(|part| !part.is_empty() && part.parse::<u32>() == Ok(n))
}

pub fn parse_csv(text: &str) -> Vec<Vec<String>> {
    text.trim_start_matches('\u{feff}')
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            l.split(',')
                .map(|c| c.trim().trim_matches('"').trim().to_string())
                .collect()
        })
        .collect()
}

pub fn to_csv(head: &str, rows: &[Vec<String>]) -> String {
    let mut out = format!("{head}\n");
    for row in rows {
        out.push_str(&row.join(","));
        out.push('\n');
    }
    out
}

pub fn row(cells: &[&str]) -> Vec<String> {
    cells.iter().map(|c| c.to_string()).collect()
}

pub fn number(cell: &str) -> Option<f64> {
    cell.trim()
        .trim_start_matches(['¥', '￥', '$'])
        .trim_end_matches(['元', ' '])
        .trim()
        .parse()
        .ok()
}

fn same_cell(a: &str, b: &str) -> bool {
    if a.trim().eq_ignore_ascii_case(b.trim()) {
        return true;
    }
    matches!((number(a), number(b)), (Some(x), Some(y)) if (x - y).abs() < 0.005)
}

fn same_row(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same_cell(x, y))
}

/// Header must match; rows must match, in order only when asked.
pub fn expect_csv(
    got: &[Vec<String>],
    head: &str,
    want: &[Vec<String>],
    ordered: bool,
) -> Result<()> {
    let head: Vec<String> = head.split(',').map(str::to_string).collect();
    let Some((first, rows)) = got.split_first() else {
        bail!("表格是空的");
    };
    ensure!(
        same_row(first, &head),
        "表头应为 {}，实际是 {}",
        head.join(","),
        first.join(",")
    );
    ensure!(
        rows.len() == want.len(),
        "应有 {} 行，实际 {} 行",
        want.len(),
        rows.len()
    );
    if ordered {
        for (i, (g, w)) in rows.iter().zip(want).enumerate() {
            ensure!(
                same_row(g, w),
                "第 {} 行应为 {}，实际是 {}",
                i + 1,
                w.join(","),
                g.join(",")
            );
        }
    } else {
        for w in want {
            ensure!(
                rows.iter().any(|g| same_row(g, w)),
                "缺少这一行：{}",
                w.join(",")
            );
        }
    }
    Ok(())
}

/// Codes like `A-12345` found in text.
pub fn codes(text: &str, prefix: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut rest = text;
    while let Some(at) = rest.find(prefix) {
        let tail = &rest[at + prefix.len()..];
        let digits: String = tail.chars().take_while(char::is_ascii_digit).collect();
        if !digits.is_empty() {
            out.insert(format!("{prefix}{digits}"));
        }
        rest = tail;
    }
    out
}

pub fn expect_set(got: BTreeSet<String>, want: &[String]) -> Result<()> {
    let want: BTreeSet<String> = want.iter().cloned().collect();
    let missing: Vec<_> = want.difference(&got).cloned().collect();
    let extra: Vec<_> = got.difference(&want).cloned().collect();
    ensure!(
        missing.is_empty() && extra.is_empty(),
        "缺少 [{}]，多出 [{}]",
        missing.join(" "),
        extra.join(" ")
    );
    Ok(())
}

pub fn field<'a>(fields: &'a super::site::Fields, key: &str) -> &'a str {
    fields.get(key).map(|v| v.trim()).unwrap_or("")
}

pub fn expect_eq(what: &str, got: &str, want: &str) -> Result<()> {
    ensure!(
        squash(got) == squash(want),
        "{what}应为「{want}」，实际是「{got}」"
    );
    Ok(())
}

pub fn list_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in fs::read_dir(&d).into_iter().flatten().flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push(path);
            } else {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}
