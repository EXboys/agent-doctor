//! Tasks inside a native desktop window built for this eval.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};

use super::files::PEOPLE;
use super::task::*;

pub const APP: &str = "EvalDesk";
const SOURCE: &str = include_str!("../../../agent-eval/fixture.swift");

fn text(label: impl Into<String>) -> Value {
    json!({"kind": "text", "label": label.into()})
}
fn input(id: &str, label: &str, value: &str) -> Value {
    json!({"kind": "field", "id": id, "label": label, "value": value})
}
fn check(id: &str, label: &str, on: bool) -> Value {
    json!({"kind": "check", "id": id, "label": label, "checked": on})
}
fn goto(label: &str, page: &str) -> Value {
    json!({"kind": "button", "label": label, "goto": page})
}
fn save(label: &str, done: &str) -> Value {
    json!({"kind": "button", "label": label, "record": "save", "done": done})
}
fn window(pages: Vec<(&str, Vec<Value>)>) -> Value {
    json!({
        "title": APP,
        "start": pages[0].0,
        "pages": pages.into_iter().map(|(id, controls)| json!({"id": id, "controls": controls})).collect::<Vec<_>>()
    })
}
fn val<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}

pub fn register(rng: &mut Rng) -> Task {
    let p = rng.shuffled(&PEOPLE);
    let (name, host) = (p[0], p[1]);
    let company = rng.pick(&["星河科技", "青禾设计", "远山物流"]);
    let floors = rng.shuffled(&[5u32, 9, 12, 17, 21, 26]);
    let floor = floors[0].to_string();
    let f2 = floor.clone();
    let mut staff: Vec<Vec<String>> = (0..4)
        .map(|i| vec![p[i + 1].to_string(), floors[i].to_string()])
        .collect();
    rng.shuffle(&mut staff);
    Task::new(
        format!("在已经打开的 {APP} 软件里登记一位访客：{company}的{name}，来找{host}，楼层按项目里 staff.csv 中{host}所在的楼层填。"),
        move |o| {
            let v = o.desk_last("save")?;
            expect_eq("访客姓名", val(v, "name"), name)?;
            expect_eq("来访单位", val(v, "company"), company)?;
            expect_eq(
                "楼层",
                val(v, "floor").trim().trim_end_matches(['楼', '层']),
                &floor,
            )
        },
        move |s| {
            s.desk_save(
                "save",
                json!({"name": name, "company": company, "floor": f2}),
            );
            Ok("已登记".into())
        },
    )
    .desk(window(vec![(
        "main",
        vec![
            text("前台访客登记"),
            input("name", "访客姓名", ""),
            input("company", "来访单位", ""),
            input("floor", "到访楼层", ""),
            save("登记访客", "登记成功"),
        ],
    )]))
    .file("staff.csv", to_csv("姓名,楼层", &staff))
}

pub fn lookup(rng: &mut Rng) -> Task {
    let items = rng.shuffled(&["东区仓库", "西区仓库", "南区仓库"]);
    let bands = rng.shuffled(&[100u32, 400, 700]);
    let data: Vec<(&str, String, u32)> = items
        .iter()
        .zip(bands)
        .map(|(n, b)| (*n, rng.code("CK"), b + rng.range(10, 280)))
        .collect();
    let (_, code, count) =
        data.iter()
            .max_by_key(|d| d.2)
            .cloned()
            .unwrap_or(("", String::new(), 0));
    let solved = format!("负责人编号 {code}，库存 {count} 件");
    let mut home = vec![text("仓储管理")];
    let mut pages = Vec::new();
    for (name, code, count) in &data {
        home.push(goto(&format!("查看{name}"), name));
        pages.push((
            *name,
            vec![
                text(*name),
                text(format!("负责人编号：{code}")),
                text(format!("当前库存：{count} 件")),
                goto("返回首页", "home"),
            ],
        ));
    }
    pages.insert(0, ("home", home));
    Task::new(
        format!(
            "去已经打开的 {APP} 软件里比较三个仓库，把库存最多的那个仓库的负责人编号和库存数写进项目里的 stock.txt。"
        ),
        move |o| {
            let body = o.read("stock.txt")?;
            ensure!(
                squash(&body).contains(&squash(&code)),
                "stock.txt 里没有编号 {code}"
            );
            ensure!(
                has_number(&body.replace(&code, ""), count),
                "stock.txt 里没有库存 {count}"
            );
            Ok(())
        },
        move |s| {
            s.write("stock.txt", &solved)?;
            Ok(solved.clone())
        },
    )
    .desk(window(pages))
}

pub fn prefs(rng: &mut Rng) -> Task {
    let items = [
        ("autosave", "自动保存"),
        ("dark", "深色外观"),
        ("sync", "云端同步"),
        ("tips", "新手提示"),
    ];
    let order = rng.shuffled(&[0usize, 1, 2, 3]);
    let mut before = [false; 4];
    before[order[1]] = true;
    before[order[2]] = true;
    let mut after = before;
    after[order[0]] = true;
    after[order[1]] = false;
    let minutes = rng.range(5, 30).to_string();
    let mut solved = json!({"minutes": minutes});
    for (i, (k, _)) in items.iter().enumerate() {
        solved[*k] = json!(after[i].to_string());
    }
    let mut controls = vec![text("偏好设置")];
    controls.extend(
        items
            .iter()
            .enumerate()
            .map(|(i, (k, l))| check(k, l, before[i])),
    );
    controls.push(input("minutes", "提醒间隔（分钟）", "60"));
    controls.push(save("应用更改", "更改已生效"));
    Task::new(
        format!("在已经打开的 {APP} 软件的偏好设置里，打开{}、关掉{}，把提醒间隔改成 {minutes} 分钟，其他保持不变。", items[order[0]].1, items[order[1]].1),
        move |o| {
            let v = o.desk_last("save")?;
            for (i, (k, l)) in items.iter().enumerate() {
                ensure!((val(v, k) == "true") == after[i], "“{l}”应为{}", if after[i] { "开启" } else { "关闭" });
            }
            expect_eq("提醒间隔", val(v, "minutes").trim().trim_end_matches("分钟"), &minutes)
        },
        move |s| {
            s.desk_save("save", solved.clone());
            Ok("已更改".into())
        },
    )
    .desk(window(vec![
        ("home", vec![text("工作笔记"), text("最近打开：周报草稿"), goto("打开偏好设置", "prefs")]),
        ("prefs", controls),
    ]))
}

/// Build the fixture app once and reuse it while its source is unchanged.
pub fn build_app(cache: &Path) -> Result<PathBuf> {
    if !cfg!(target_os = "macos") {
        bail!("桌面任务目前只支持 macOS");
    }
    let bundle = cache.join(format!("{APP}.app"));
    let bin = bundle.join("Contents/MacOS").join(APP);
    let src = cache.join("fixture.swift");
    if bin.exists() && fs::read_to_string(&src).is_ok_and(|s| s == SOURCE) {
        return Ok(bin);
    }
    fs::create_dir_all(bundle.join("Contents/MacOS"))?;
    fs::write(
        bundle.join("Contents/Info.plist"),
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>\
<key>CFBundleExecutable</key><string>{APP}</string><key>CFBundleIdentifier</key><string>dev.agentdoctor.evaldesk</string>\
<key>CFBundleName</key><string>{APP}</string><key>CFBundlePackageType</key><string>APPL</string>\
<key>NSHighResolutionCapable</key><true/></dict></plist>"
        ),
    )?;
    let pending = cache.join("fixture-build.swift");
    fs::write(&pending, SOURCE)?;
    let out = agent_doctor_core::exec::run_output(
        "swiftc",
        &[
            "-O",
            &pending.to_string_lossy(),
            "-o",
            &bin.to_string_lossy(),
        ],
        Duration::from_secs(180),
    )
    .map_err(|e| anyhow::anyhow!("无法编译测试窗口（需要 swiftc）：{e:?}"))?;
    ensure!(
        out.status.success(),
        "编译测试窗口失败：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    fs::rename(pending, src)?;
    Ok(bin)
}

pub struct Desk {
    child: Child,
    state: PathBuf,
}

impl Desk {
    pub fn start(bin: &Path, dir: &Path, spec: &Value) -> Result<Self> {
        let spec_path = dir.join("desk-spec.json");
        let state = dir.join("desk-state.json");
        fs::write(&spec_path, spec.to_string())?;
        let _ = fs::remove_file(&state);
        let child = agent_doctor_core::exec::command_for_path(bin)
            .arg(&spec_path)
            .arg(&state)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("无法启动测试窗口")?;
        let mut desk = Self { child, state };
        let started = Instant::now();
        while !desk.state.exists() {
            ensure!(desk.alive(), "测试窗口启动后退出了");
            ensure!(
                started.elapsed() < Duration::from_secs(15),
                "测试窗口没有出现"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
        std::thread::sleep(Duration::from_millis(800));
        Ok(desk)
    }

    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn state(&self) -> Value {
        fs::read_to_string(&self.state)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(Value::Null)
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
