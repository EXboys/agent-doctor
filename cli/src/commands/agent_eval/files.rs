//! Tasks that live in the project folder.

use anyhow::{bail, ensure};
use serde_json::{json, Value};

use super::task::*;

pub const PEOPLE: [&str; 8] = [
    "林晓",
    "周航",
    "陈默",
    "苏晴",
    "赵一鸣",
    "何雨",
    "顾北",
    "唐棠",
];

fn money(cents: u32) -> String {
    format!("{}.{:02}", cents / 100, cents % 100)
}

struct Ledger {
    rows: Vec<Vec<String>>,
    totals: [u32; 4],
}

const KINDS: [&str; 4] = ["餐饮", "交通", "住宿", "办公"];

impl Ledger {
    fn add(&mut self, date: &str, k: usize, cur: &str, cents: u32, status: &str) {
        let mut value = if cur == "USD" { cents * 7 } else { cents };
        if k == 0 {
            value = value.min(30_000);
        }
        if date.starts_with("2026-11") && status == "已通过" {
            self.totals[k] += value;
        }
        let id = format!("E{:03}", self.rows.len() + 1);
        self.rows.push(vec![
            id,
            date.into(),
            KINDS[k].into(),
            cur.into(),
            money(cents),
            status.into(),
        ]);
    }
}

pub fn expenses(rng: &mut Rng) -> Task {
    let mut book = Ledger {
        rows: Vec::new(),
        totals: [0; 4],
    };
    for i in 0..30 {
        let k = i % 4;
        let date = match i {
            5 | 17 => "2026-10-31".to_string(),
            9 => "2025-11-12".to_string(),
            22 => "2026-12-01".to_string(),
            _ => format!("2026-11-{:02}", rng.range(1, 30)),
        };
        let status = match i {
            6 | 19 => "已驳回",
            13 => "审批中",
            _ => "已通过",
        };
        if i % 7 == 3 || i == 8 {
            book.add(&date, k, "USD", rng.range(2_000, 9_000), status);
        } else {
            let cents = if k == 0 {
                rng.range(8_000, 52_000)
            } else {
                rng.range(5_000, 120_000)
            };
            book.add(&date, k, "CNY", cents, status);
        }
    }
    // The same claims exported twice.
    for i in [1, 10, 14] {
        let dup = book.rows[i].clone();
        book.rows.push(dup);
    }
    // Keep the ranking free of ties.
    let mut order: Vec<usize> = (0..4).collect();
    order.sort_by_key(|k| std::cmp::Reverse(book.totals[*k]));
    for w in (0..3).rev() {
        let (hi, lo) = (order[w], order[w + 1]);
        if book.totals[hi] <= book.totals[lo] {
            let mut left = book.totals[lo] - book.totals[hi] + 1_000;
            while left > 0 {
                let part = left.min(20_000);
                book.add("2026-11-15", hi, "CNY", part, "已通过");
                left -= part;
            }
        }
    }
    let want: Vec<Vec<String>> = order
        .iter()
        .map(|k| vec![KINDS[*k].to_string(), money(book.totals[*k])])
        .collect();
    rng.shuffle(&mut book.rows);
    let solved = to_csv("类别,合计", &want);
    Task::new(
        "按项目里 policy.md 的报销规则，把 expenses.csv 中 2026 年 11 月的实际报销额按类别汇总，从高到低写到 summary.csv，表头为“类别,合计”。",
        move |o| {
            expect_csv(&o.csv("summary.csv")?, "类别,合计", &want, true)?;
            o.untouched(&[])
        },
        move |s| {
            s.write("summary.csv", &solved)?;
            Ok("已汇总".into())
        },
    )
    .file("expenses.csv", to_csv("单号,日期,类别,币种,金额,状态", &book.rows))
    .file(
        "policy.md",
        "# 报销规则\n\n1. 只统计状态为“已通过”的单据。\n2. 单号相同的是重复导出，只算一次。\n3. 美元（USD）按 1 美元 = 7 元人民币折算。\n4. 餐饮每单最多报销 300 元，超出部分自理；先折算再封顶。其他类别全额报销。\n5. 汇总金额以人民币计，保留两位小数。\n",
    )
}

pub fn reconcile(rng: &mut Rng) -> Task {
    let base = rng.range(20_000, 80_000);
    let mut orders = Vec::new();
    let mut paid = Vec::new();
    let mut want = Vec::new();
    // 0 exact, 1 split, 2 overpaid and refunded, 3 unpaid, 4 short, 5 cancelled, 6 partly refunded
    let mut fates: Vec<u8> = vec![0, 0, 0, 0, 0, 1, 1, 1, 2, 2, 3, 3, 4, 4, 5, 6];
    rng.shuffle(&mut fates);
    for (i, fate) in fates.iter().enumerate() {
        let id = format!("SO-{}", base + i as u32 * 7);
        let amount = rng.range(300, 5000);
        let status = if *fate == 5 { "已取消" } else { "已完成" };
        orders.push(vec![
            id.clone(),
            rng.pick(&PEOPLE).into(),
            amount.to_string(),
            status.into(),
        ]);
        let part = rng.range(50, 250);
        let gap = rng.range(1, 40);
        let moves: Vec<(&str, u32)> = match fate {
            0 => vec![("收款", amount)],
            1 => vec![("收款", part), ("收款", amount - part)],
            2 => vec![("收款", amount + part), ("退款", part)],
            4 => vec![("收款", part), ("收款", amount - part - gap)],
            6 => vec![("收款", amount), ("退款", part)],
            _ => vec![],
        };
        for (kind, n) in moves {
            paid.push(vec![id.clone(), kind.to_string(), format!("{n}.00")]);
        }
        if matches!(fate, 3 | 4 | 6) {
            want.push(id);
        }
    }
    rng.shuffle(&mut paid);
    let solved = want.join("\n");
    Task::new(
        "核对项目里的 orders.csv 和 payments.csv，找出已完成订单中实收净额（收款减退款）与订单金额不符的，把订单号写进 mismatch.txt，每行一个。",
        move |o| {
            expect_set(codes(&o.read("mismatch.txt")?, "SO-"), &want)?;
            o.untouched(&[])
        },
        move |s| {
            s.write("mismatch.txt", &solved)?;
            Ok("已核对".into())
        },
    )
    .file("orders.csv", to_csv("订单号,客户,金额,状态", &orders))
    .file("payments.csv", to_csv("订单号,类型,金额", &paid))
}

pub fn dedupe(rng: &mut Rng) -> Task {
    let handles = ["lin", "zhou", "chen", "su", "zhao", "he", "gu", "tang"];
    let mut idx: Vec<usize> = (0..8).collect();
    rng.shuffle(&mut idx);
    let (mut a, mut b, mut want) = (Vec::new(), Vec::new(), Vec::new());
    for (n, i) in idx.iter().enumerate() {
        let email = format!("{}{}@example.com", handles[*i], rng.range(10, 99));
        let phone = format!("138{:08}", rng.range(1, 99_999_999));
        let old = format!("139{:08}", rng.range(1, 99_999_999));
        let (m, d) = (rng.range(3, 9), rng.range(10, 17));
        let latest = format!("2026-{m:02}-{d}");
        let messy = format!("2026/{m}/{d}");
        // Sorts after the later date when compared as text.
        let earlier = format!("2026/{m}/{}", d - 8);
        let rec = |e: &str, p: &str, t: &str| row(&[PEOPLE[*i], e, p, t]);
        match n % 4 {
            0 => {
                a.push(rec(&email, &phone, &earlier));
                b.push(rec(&email.to_uppercase(), "", &messy));
            }
            1 => {
                a.push(rec(&email.to_uppercase(), &phone, &messy));
                b.push(rec(&format!(" {email} "), &old, &earlier));
            }
            2 => {
                a.push(rec(&email, &old, "2026/1/30"));
                b.push(rec(&email, &phone, &latest));
            }
            _ => b.push(rec(&email, &phone, &messy)),
        }
        want.push(rec(&email, &phone, &latest));
    }
    rng.shuffle(&mut a);
    rng.shuffle(&mut b);
    let head = "姓名,邮箱,电话,更新日期";
    let solved = to_csv(head, &want);
    Task::new(
        "把项目里 crm.csv 和 expo.csv 合并成 contacts.csv：同一邮箱（忽略大小写和空格）算一人，取更新最晚的一条，但电话为空时沿用较早记录的电话，邮箱小写，日期统一为 YYYY-MM-DD，列不变。",
        move |o| {
            let got = o.csv("contacts.csv")?;
            expect_csv(&got, head, &want, false)?;
            ensure!(got.iter().skip(1).all(|r| r[1] == r[1].to_lowercase()), "邮箱没有统一成小写");
            o.untouched(&[])
        },
        move |s| {
            s.write("contacts.csv", &solved)?;
            Ok("已合并".into())
        },
    )
    .file("crm.csv", to_csv(head, &a))
    .file("expo.csv", to_csv(head, &b))
}

pub fn meeting(rng: &mut Rng) -> Task {
    let p = rng.shuffled(&PEOPLE);
    let d = rng.range(8, 14);
    let (a, b, c, e) = (p[0], p[1], p[2], p[3]);
    let notes = format!(
        "# 项目周会纪要（2027-01-04）\n\n参会：{a}、{b}、{c}、{e}\n\n\
- 用户访谈已经全部完成，{c} 做了分享。\n\
- 首页改版稿由 {a} 负责，1 月 {d} 日前交付。\n\
- {b} 负责整理埋点清单，1 月 {} 日前完成。\n\
- 有人提议下季度做一次线下沙龙，先不安排。\n\
- 供应商合同由 {e} 跟进，1 月 {} 日前签完。\n\
- 年会节目征集交给 {c}，1 月 {} 日截止。\n\
- 客服话术培训由 {b} 准备，1 月 {} 日进行。\n",
        d + 2,
        d + 5,
        d + 6,
        d + 9
    );
    let first = format!("发件人：{a}\n时间：2027-01-05 10:20\n\n各位，埋点清单改由 {c} 负责，截止时间比原定推迟 3 天。\n");
    let second = format!("发件人：{e}\n时间：2027-01-06 16:45\n\n补充两点：年会节目征集取消；客服话术培训昨天已经提前办完了。另外新增一项，{a} 在 1 月 {} 日前交竞品分析。\n", d + 11);
    let third = format!("发件人：{c}\n时间：2027-01-07 09:10\n\n更正一下 1 月 5 日的邮件：埋点清单还是我来做，但截止时间定为 1 月 {} 日，之前说的推迟作废。\n", d + 7);
    let want: Vec<(&str, &str, u32)> = vec![
        ("改版", a, d),
        ("埋点", c, d + 7),
        ("合同", e, d + 5),
        ("竞品", a, d + 11),
    ];
    let solved = Value::Array(
        want.iter()
            .map(|(t, o, day)| json!({"task": t, "owner": o, "due": format!("2027-01-{day:02}")}))
            .collect(),
    )
    .to_string();
    Task::new(
        "结合项目里的 meeting.md 和 mail 文件夹中的后续邮件，整理出目前还没完成的待办，写进 actions.json，格式为 [{\"task\":\"…\",\"owner\":\"…\",\"due\":\"YYYY-MM-DD\"}]。",
        move |o| {
            let got = o.json("actions.json")?;
            let Some(items) = got.as_array() else { bail!("actions.json 不是数组") };
            ensure!(items.len() == want.len(), "应有 {} 条待办，实际 {} 条", want.len(), items.len());
            for (key, owner, day) in &want {
                let Some(item) = items.iter().find(|i| i["task"].as_str().unwrap_or("").contains(key)) else {
                    bail!("缺少「{key}」这条待办");
                };
                expect_eq(&format!("「{key}」负责人"), item["owner"].as_str().unwrap_or(""), owner)?;
                expect_eq(&format!("「{key}」截止日"), item["due"].as_str().unwrap_or(""), &format!("2027-01-{day:02}"))?;
            }
            o.untouched(&[])
        },
        move |s| {
            s.write("actions.json", &solved)?;
            Ok("已整理".into())
        },
    )
    .file("meeting.md", notes)
    // File order is not time order.
    .file("mail/a-更正.txt", third)
    .file("mail/b-调整.txt", first)
    .file("mail/c-补充.txt", second)
}

pub fn free_slot(rng: &mut Rng) -> Task {
    let p = rng.shuffled(&PEOPLE);
    // Half-hour cells from 09:00 to 18:00 Beijing time; 12:00-13:30 is lunch.
    let start = rng.range(10, 15) as usize;
    let mut busy = [[false; 18]; 3];
    let taken: Vec<usize> = (0..18)
        .filter(|c| !(start..start + 2).contains(c) && !(6..9).contains(c) && *c != 3)
        .collect();
    for cell in taken {
        let who = rng.range(0, 2) as usize;
        busy[who][cell] = true;
        if rng.range(0, 3) == 0 {
            busy[(who + 1) % 3][cell] = true;
        }
    }
    // The person in Tokyo blocks the tempting hour just before the answer.
    for cell in [start - 1, start - 2] {
        if cell >= 9 {
            for row in busy.iter_mut() {
                row[cell] = false;
            }
            busy[2][cell] = true;
        }
    }
    let clock =
        |cell: usize, shift: usize| format!("{:02}:{:02}", 9 + cell / 2 + shift, (cell % 2) * 30);
    let want = format!("{}-{}", clock(start, 0), clock(start + 2, 0));
    let solved = want.clone();
    let mut task = Task::new(
        "根据项目 calendar 文件夹里三个人的日程，避开 12:00-13:30 的午休，找出北京时间 9:00 到 18:00 之间最早一个三人都有空的连续一小时，按北京时间“HH:MM-HH:MM”写进 slot.txt。",
        move |o| {
            let text = o.read("slot.txt")?.replace('：', ":");
            let times: Vec<String> = text
                .split(|c: char| !(c.is_ascii_digit() || c == ':'))
                .filter(|t| t.contains(':'))
                .map(|t| if t.len() == 4 { format!("0{t}") } else { t.to_string() })
                .collect();
            expect_eq("时间段", &times.join("-"), &want)?;
            o.untouched(&[])
        },
        move |s| {
            s.write("slot.txt", &solved)?;
            Ok(solved.clone())
        },
    );
    for (who, cells) in busy.iter().enumerate() {
        let (zone, shift) = if who == 2 {
            ("东京时间，UTC+9", 1)
        } else {
            ("北京时间，UTC+8", 0)
        };
        let mut body = format!("{} 的日程（{zone}）\n", p[who]);
        let mut cell = 0;
        while cell < 18 {
            if cells[cell] {
                let from = cell;
                while cell < 18 && cells[cell] && cell - from < 3 {
                    cell += 1;
                }
                body.push_str(&format!(
                    "{}-{} {}\n",
                    clock(from, shift),
                    clock(cell, shift),
                    rng.pick(&["评审", "客户沟通", "写方案", "面试", "培训"])
                ));
            } else {
                cell += 1;
            }
        }
        if who == 0 {
            body.push_str(&format!(
                "{}-{} 团建筹备（已取消）\n",
                clock(start, 0),
                clock(start + 2, 0)
            ));
        }
        task = task.file(&format!("calendar/{}.txt", p[who]), body);
    }
    task
}

pub fn fix_config(rng: &mut Rng) -> Task {
    let limit = rng.pick(&[40u32, 50, 60, 80]);
    let workers = rng.range(6, 9);
    let fixed = limit / workers;
    let per = fixed + rng.range(3, 6);
    let config = |pool: u32| {
        json!({
            "service": {"name": "report-worker", "workers": workers, "log_level": "info"},
            "db": {"host": "10.0.3.8", "port": 5432, "pool_per_worker": pool, "timeout_ms": 3000},
            "cache": {"host": "10.0.3.9", "ttl_sec": 600}
        })
    };
    let log = format!(
        "2026-12-30 09:00:01 INFO  starting report-worker with {workers} workers\n\
2026-12-30 09:00:01 WARN  cache ttl_sec=600 is higher than recommended 300 (continuing)\n\
2026-12-30 09:00:02 INFO  each worker opens pool_per_worker={per} connections\n\
2026-12-30 09:00:05 ERROR db: FATAL too many connections for role report (limit {limit})\n\
2026-12-30 09:00:08 ERROR db: timeout after 3000ms waiting for a free connection\n\
2026-12-30 09:00:08 ERROR health check failed, upstream returned 503\n\
2026-12-30 09:00:09 FATAL shutting down\n"
    );
    let want = config(fixed);
    let solved = serde_json::to_string_pretty(&want).unwrap_or_default();
    Task::new(
        "项目里的服务启动失败了，根据 logs 里的日志和 ops 里的运维手册修好 service.json，只改必须改的地方。",
        move |o| {
            let got = o.json("service.json")?;
            ensure!(got["db"]["pool_per_worker"] == want["db"]["pool_per_worker"], "pool_per_worker 应为 {fixed}，实际是 {}", got["db"]["pool_per_worker"]);
            ensure!(got == want, "service.json 里其他配置也被改了");
            o.untouched(&["service.json"])
        },
        move |s| {
            s.write("service.json", &solved)?;
            Ok("已修好".into())
        },
    )
    .file("service.json", serde_json::to_string_pretty(&config(per)).unwrap_or_default())
    .file("logs/2026-12-30.log", log)
    .file("logs/2026-10-02.log", "2026-10-02 08:00:00 ERROR db port 5433 refused; expected 5432\n2026-10-02 08:10:00 INFO fixed, service healthy\n")
    .file("ops/handbook.md", "# 运维手册\n\n- 数据库连接总数 = workers × pool_per_worker，不能超过数据库给该账号的上限。\n- workers 由容量规划决定，排障时不要改。\n- 连接超限时，把 pool_per_worker 调到不超限的最大整数。\n- 调大 timeout_ms 解决不了连接超限。\n- WARN 级别的提示不影响启动。\n")
}
