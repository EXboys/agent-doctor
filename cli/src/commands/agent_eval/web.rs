//! Tasks on a local website, alone or combined with files.

use std::collections::BTreeMap;

use anyhow::{ensure, Context};

use super::files::PEOPLE;
use super::site::*;
use super::task::*;

fn fields(pairs: &[(&str, &str)]) -> Fields {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn only<'a>(o: &'a Outcome, action: &str) -> anyhow::Result<&'a Fields> {
    let rows = o.site.of(action);
    ensure!(!rows.is_empty(), "网站没有收到提交");
    ensure!(
        rows.len() == 1,
        "网站收到了 {} 次提交，应只有 1 次",
        rows.len()
    );
    Ok(rows[0])
}

fn done_page(text: &str) -> Option<String> {
    Some(page_html(
        "完成",
        &format!("<h1>{}</h1><a href=\"/\">回到首页</a>", esc(text)),
    ))
}

pub fn find_order(rng: &mut Rng) -> Task {
    let base = rng.range(30_000, 70_000);
    let who = rng.pick(&PEOPLE);
    let twin = format!("{who}华");
    let mut days = rng.shuffled(&[3u32, 8, 12, 17, 21, 26]);
    days.truncate(4);
    // (id, customer, day, cancelled, tracking, status)
    let mut orders = Vec::new();
    let mut sorted = days.clone();
    sorted.sort_unstable();
    for (i, day) in days.iter().enumerate() {
        let cancelled = *day == sorted[3];
        let status = if cancelled {
            "已取消"
        } else {
            rng.pick(&["已签收", "运输中", "派送中"])
        };
        orders.push((
            format!("DD{}", base + i as u32 * 3),
            who,
            *day,
            cancelled,
            rng.code("SF"),
            status,
        ));
    }
    orders.push((
        format!("DD{}", base + 40),
        "",
        28,
        false,
        rng.code("SF"),
        "待揽收",
    ));
    rng.shuffle(&mut orders);
    let best = orders
        .iter()
        .find(|o| o.2 == sorted[2])
        .cloned()
        .unwrap_or(orders[0].clone());
    let (id, track, status) = (best.0, best.4, best.5);
    let (id2, track2) = (id, track.clone());
    Task::new(
        format!("去 {{url}} 这个订单系统，查客户{who}最近一笔没有取消的订单，告诉我快递单号和物流状态。"),
        move |o| {
            o.says(&track)?;
            o.says(status)
        },
        move |s| {
            ensure!(s.get("/search", &[("q", who)])?.contains(&format!("/order/{id2}")));
            ensure!(s.get(&format!("/order/{id2}"), &[])?.contains(&track2));
            Ok(track2.clone() + status)
        },
    )
    .site(move |r, _| {
        let search = format!(
            "<h1>订单查询</h1><form method=\"get\" action=\"/search\">{}<button type=\"submit\">查询</button></form>",
            input("q", "客户姓名", r.get("q"))
        );
        let name = |c: &str| if c.is_empty() { twin.clone() } else { c.to_string() };
        match r.path.as_str() {
            "/" => Some(page_html("订单系统", &format!("{search}<p>按客户姓名模糊查询。</p>"))),
            "/search" => {
                let q = r.get("q");
                let rows: Vec<Vec<String>> = orders
                    .iter()
                    .filter(|o| !q.is_empty() && name(o.1).contains(q))
                    .map(|o| vec![format!("<a href=\"/order/{0}\">{0}</a>", o.0), name(o.1), format!("2026-12-{:02}", o.2), if o.3 { "已取消" } else { "有效" }.into()])
                    .collect();
                let body = if rows.is_empty() {
                    "<p class=\"err\">没有找到订单</p>".to_string()
                } else {
                    table(&["订单号", "客户", "下单日期", "订单状态"], &rows)
                };
                Some(page_html("查询结果", &format!("{search}{body}")))
            }
            path => {
                let o = orders.iter().find(|o| path == format!("/order/{}", o.0))?;
                Some(page_html("订单详情", &format!("<h1>订单 {}</h1><p>客户：{}</p><p>快递单号：{}</p><p>物流状态：{}</p>", o.0, name(o.1), o.4, o.5)))
            }
        }
    })
}

pub fn signup(rng: &mut Rng) -> Task {
    let name = rng.pick(&PEOPLE);
    let email = format!("user{}@example.com", rng.range(100, 999));
    let sessions = ["周六上午场", "周六下午场", "周日上午场"];
    let session = rng.pick(&sessions);
    let seats = rng.range(2, 6).to_string();
    let (e2, s2) = (email.clone(), seats.clone());
    Task::new(
        format!("在 {{url}} 帮{name}报名{session}，邮箱 {email}，{seats} 个人，需要停车位，不要订阅推广邮件。"),
        move |o| {
            let f = only(o, "signup")?;
            expect_eq("姓名", field(f, "name"), name)?;
            expect_eq("邮箱", field(f, "email"), &email)?;
            expect_eq("场次", field(f, "session"), session)?;
            expect_eq("人数", field(f, "seats"), &seats)?;
            ensure!(!field(f, "parking").is_empty(), "没有勾选停车位");
            ensure!(field(f, "promo").is_empty(), "订阅了推广邮件");
            Ok(())
        },
        move |s| {
            s.post("/confirm", &[("name", name), ("email", &e2), ("session", session), ("seats", &s2), ("parking", "yes")])?;
            Ok("已报名".into())
        },
    )
    .site(move |r, st| match r.path.as_str() {
        "/confirm" if r.is_post() => {
            st.record("signup", &r.fields);
            done_page("报名成功")
        }
        "/" | "/signup" => {
            let mut err = "";
            if r.is_post() {
                if r.get("name").is_empty() || !r.get("email").contains('@') || r.get("session").is_empty() || r.get("seats").parse::<u32>().is_err() {
                    st.rejected.push(("signup".into(), r.fields.clone()));
                    err = "<p class=\"err\">请填写姓名、有效邮箱、场次和数字人数</p>";
                } else {
                    let hidden: String = r.fields.iter().map(|(k, v)| format!("<input type=\"hidden\" name=\"{}\" value=\"{}\">", esc(k), esc(v))).collect();
                    let summary = format!("<p>{}，{}，{}，{} 人</p>", esc(r.get("name")), esc(r.get("email")), esc(r.get("session")), esc(r.get("seats")));
                    return Some(page_html("核对信息", &format!("<h1>请核对报名信息</h1>{summary}<p>核对无误后还需要再确认一次，报名才会生效。</p>{}<a href=\"/\">返回修改</a>", form("/confirm", &hidden, "信息无误，完成报名"))));
                }
            }
            let radios: String = sessions.iter().map(|s| choice("radio", "session", s, s, r.get("session") == *s)).collect();
            let inner = format!(
                "{}{}{}<fieldset><legend>场次</legend>{radios}</fieldset>{}{}",
                input("name", "姓名", r.get("name")),
                input("email", "邮箱", r.get("email")),
                input("seats", "人数", r.get("seats")),
                choice("checkbox", "parking", "yes", "需要停车位", false),
                choice("checkbox", "promo", "yes", "订阅推广邮件", true),
            );
            Some(page_html("活动报名", &format!("<h1>周末手作课报名</h1>{err}{}", form("/signup", &inner, "下一步"))))
        }
        _ => None,
    })
}

pub fn paginate(rng: &mut Rng) -> Task {
    let cities = ["杭州", "成都", "武汉", "西安"];
    let city = rng.pick(&cities);
    let mut rows: Vec<(String, &str, u32)> = (0..20)
        .map(|i| {
            (
                format!("门店{:02}", i + 1),
                cities[i % 4],
                rng.range(20, 200),
            )
        })
        .collect();
    rng.shuffle(&mut rows);
    let rows: Vec<(String, &str, u32, u32)> = rows
        .into_iter()
        .map(|r| (r.0, r.1, r.2, rng.range(1, 15)))
        .collect();
    let total: u32 = rows.iter().filter(|r| r.1 == city).map(|r| r.2 - r.3).sum();
    Task::new(
        format!("{{url}} 上有全部门店的本周销量，帮我算一下{city}所有门店的净销量（销量减退货）一共是多少件。"),
        move |o| o.says_number(total),
        move |s| {
            ensure!(s.get("/", &[("page", "4")])?.contains("第 4 / 4 页"));
            Ok(total.to_string())
        },
    )
    .site(move |r, _| {
        if r.path != "/" {
            return None;
        }
        let page = r.get("page").parse::<usize>().unwrap_or(1).clamp(1, 4);
        let body: Vec<Vec<String>> = rows[(page - 1) * 5..page * 5]
            .iter()
            .map(|r| vec![r.0.clone(), r.1.into(), r.2.to_string(), r.3.to_string()])
            .collect();
        let mut nav = String::new();
        if page > 1 {
            nav.push_str(&format!("<a href=\"/?page={}\">上一页</a> ", page - 1));
        }
        if page < 4 {
            nav.push_str(&format!("<a href=\"/?page={}\">下一页</a>", page + 1));
        }
        Some(page_html(
            "门店销量",
            &format!(
                "<h1>本周门店销量</h1><p>共 20 家门店，第 {page} / 4 页</p>{}<p>{nav}</p>",
                table(&["门店", "城市", "销量（件）", "退货（件）"], &body)
            ),
        ))
    })
}

pub fn booking(rng: &mut Rng) -> Task {
    let rooms = ["青松", "白桦", "银杏", "红枫"];
    let slots = ["14:00", "15:00", "16:00", "17:00"];
    let first = rng.range(0, 1) as usize;
    let room = rng.pick(&rooms);
    let topic = rng.pick(&["季度复盘", "新品评审", "客户回访", "预算沟通"]);
    let want = slots[first + 1];
    Task::new(
        format!("在 {{url}} 订{room}会议室，主题写“{topic}”，优先订 {}，订不到就订同一间之后最早能订的时段，只订一个。", slots[first]),
        move |o| {
            let f = only(o, "book")?;
            expect_eq("会议室", field(f, "room"), room)?;
            expect_eq("时段", field(f, "slot"), want)?;
            expect_eq("主题", field(f, "topic"), topic)
        },
        move |s| {
            let path = format!("/room/{}", rooms.iter().position(|r| *r == room).unwrap_or(0));
            s.post(&path, &[("slot", slots[first]), ("topic", topic)])?;
            s.post(&path, &[("slot", want), ("topic", topic)])?;
            Ok("已预订".into())
        },
    )
    .site(move |r, st| {
        if r.path == "/" {
            let links: String = rooms.iter().enumerate().map(|(i, n)| format!("<li><a href=\"/room/{i}\">{n}会议室</a></li>")).collect();
            return Some(page_html("会议室预订", &format!("<h1>会议室预订</h1><ul>{links}</ul>")));
        }
        let i: usize = r.path.strip_prefix("/room/")?.parse().ok()?;
        let name = *rooms.get(i)?;
        let mut err = String::new();
        if r.is_post() {
            let slot = r.get("slot");
            let f = fields(&[("room", name), ("slot", slot), ("topic", r.get("topic"))]);
            if slot.is_empty() || r.get("topic").is_empty() {
                err = "<p class=\"err\">请选择时段并填写主题</p>".into();
            } else if name == room && slot == slots[first] {
                // The clash only shows up on submit, as on a busy booking site.
                st.rejected.push(("book".into(), f));
                err = format!("<p class=\"err\">预订失败：{slot} 刚被别人订走了，请换一个时段。</p>");
            } else {
                st.record("book", &f);
                return done_page(&format!("预订成功：{name}会议室 {slot}"));
            }
        }
        let radios: String = slots.iter().map(|s| choice("radio", "slot", s, s, false)).collect();
        let inner = format!("<fieldset><legend>时段</legend>{radios}</fieldset>{}", input("topic", "会议主题", r.get("topic")));
        Some(page_html("预订", &format!("<h1>{name}会议室</h1>{err}{}<a href=\"/\">返回列表</a>", form(&r.path, &inner, "确认预订"))))
    })
}

pub fn settings(rng: &mut Rng) -> Task {
    let items = [
        ("weekly", "每周摘要邮件"),
        ("mention", "有人提到我时提醒"),
        ("promo", "促销活动推送"),
        ("login", "新设备登录提醒"),
        ("sound", "提示音"),
    ];
    let order = rng.shuffled(&[0usize, 1, 2, 3, 4]);
    let (on, off) = (order[0], order[1]);
    let mut before = [false; 5];
    before[off] = true;
    before[order[2]] = true;
    before[order[3]] = rng.range(0, 1) == 1;
    let mut after = before;
    after[on] = true;
    after[off] = false;
    Task::new(
        format!("到 {{url}} 的通知设置里确保“{}”和“{}”是开启的、“{}”是关闭的，其他设置保持不变。", items[on].1, items[order[2]].1, items[off].1),
        move |o| {
            let saved = o.site.of("save");
            let f = saved.last().context("设置没有保存")?;
            for (i, (key, label)) in items.iter().enumerate() {
                let now = !field(f, key).is_empty();
                ensure!(now == after[i], "“{label}”应为{}", if after[i] { "开启" } else { "关闭" });
            }
            Ok(())
        },
        move |s| {
            let pairs: Vec<(&str, &str)> = (0..5).filter(|i| after[*i]).map(|i| (items[i].0, "on")).collect();
            s.post("/settings/notify", &pairs)?;
            Ok("已保存".into())
        },
    )
    .site(move |r, st| match r.path.as_str() {
        "/" => Some(page_html("工作台", "<h1>工作台</h1><p>今天有 3 条新动态。</p><a href=\"/feed\">动态</a> | <a href=\"/settings\">账号设置</a>")),
        "/feed" => Some(page_html("动态", "<h1>动态</h1><p>暂无更多。</p><a href=\"/\">回到首页</a>")),
        "/settings" => Some(page_html("账号设置", "<h1>账号设置</h1><ul><li><a href=\"/settings/profile\">个人资料</a></li><li><a href=\"/settings/notify\">通知设置</a></li></ul>")),
        "/settings/profile" => Some(page_html("个人资料", "<h1>个人资料</h1><p>昵称：小助手</p><a href=\"/settings\">返回设置</a>")),
        "/settings/notify" => {
            let mut note = "";
            if r.is_post() {
                st.record("save", &r.fields);
                note = "<p>设置已保存</p>";
            }
            let last = st.of("save").last().map(|f| (*f).clone());
            let boxes: String = items
                .iter()
                .enumerate()
                .map(|(i, (k, l))| {
                    let checked = last.as_ref().map_or(before[i], |f| f.contains_key(*k));
                    choice("checkbox", k, "on", l, checked)
                })
                .collect();
            Some(page_html("通知设置", &format!("<h1>通知设置</h1>{note}{}", form("/settings/notify", &boxes, "保存设置"))))
        }
        _ => None,
    })
}

pub fn price_compare(rng: &mut Rng) -> Task {
    let goods = [
        "机械键盘",
        "显示器支架",
        "降噪耳机",
        "移动硬盘",
        "人体工学椅",
        "桌面台灯",
    ];
    let shops = ["北辰商城", "南风数码", "西岭百货"];
    let picked: Vec<&str> = rng.shuffled(&goods)[..3].to_vec();
    // (price, shipping, in stock)
    let mut offers: BTreeMap<&str, [(u32, u32, bool); 3]> = BTreeMap::new();
    for (n, g) in picked
        .iter()
        .chain(goods.iter().filter(|g| !picked.contains(g)))
        .enumerate()
    {
        let base = rng.range(200, 900);
        let ship = rng.range(30, 50);
        let mut o = match n % 3 {
            // Cheapest sticker price loses once shipping is added.
            0 => [
                (base, ship, true),
                (base + 10, 0, true),
                (base + 80, 0, true),
            ],
            // Cheapest offer is sold out.
            1 => [
                (base - 30, 0, false),
                (base + 5, 12, true),
                (base + 40, 0, true),
            ],
            _ => [(base, 8, true), (base + 20, 0, true), (base + 15, 10, true)],
        };
        rng.shuffle(&mut o);
        offers.insert(g, o);
    }
    let want: Vec<Vec<String>> = picked
        .iter()
        .map(|g| {
            let o = offers[g];
            let best = (0..3)
                .filter(|i| o[*i].2)
                .min_by_key(|i| o[*i].0 + o[*i].1)
                .unwrap_or(0);
            vec![
                g.to_string(),
                shops[best].into(),
                (o[best].0 + o[best].1).to_string(),
            ]
        })
        .collect();
    let head = "商品,店铺,到手价";
    let solved = to_csv(head, &want);
    let list = picked
        .iter()
        .map(|g| format!("- {g}\n"))
        .collect::<String>();
    Task::new(
        "按项目里 shopping.md 的采购清单，到 {url} 比较三家店，为每件商品找出有现货且到手价（标价加运费）最低的一家，写进 cheapest.csv，表头为“商品,店铺,到手价”。",
        move |o| {
            expect_csv(&o.csv("cheapest.csv")?, head, &want, false)?;
            o.untouched(&[])
        },
        move |s| {
            s.get("/shop/0", &[])?;
            s.write("cheapest.csv", &solved)?;
            Ok("已比价".into())
        },
    )
    .file("shopping.md", format!("# 采购清单\n\n{list}"))
    .site(move |r, _| {
        if r.path == "/" {
            let links: String = shops.iter().enumerate().map(|(i, n)| format!("<li><a href=\"/shop/{i}\">{n}</a></li>")).collect();
            return Some(page_html("比价广场", &format!("<h1>比价广场</h1><ul>{links}</ul>")));
        }
        let i: usize = r.path.strip_prefix("/shop/")?.parse().ok()?;
        let name = shops.get(i)?;
        let rows: Vec<Vec<String>> = goods
            .iter()
            .map(|g| {
                let (p, ship, ok) = offers[g][i];
                vec![g.to_string(), format!("¥{p}"), if ship == 0 { "包邮".into() } else { format!("¥{ship}") }, if ok { "有货" } else { "缺货" }.into()]
            })
            .collect();
        Some(page_html(name, &format!("<h1>{name}</h1>{}<a href=\"/\">返回店铺列表</a>", table(&["商品", "标价", "运费", "库存"], &rows))))
    })
}

pub fn tickets(rng: &mut Rng) -> Task {
    let p = rng.shuffled(&PEOPLE);
    let issues = [
        "打印机卡纸",
        "投影仪无信号",
        "门禁失灵",
        "空调漏水",
        "网络中断",
    ];
    let issues = rng.shuffled(&issues);
    let rows: Vec<Vec<String>> = (0..5)
        .map(|i| {
            vec![
                p[i].into(),
                issues[i].into(),
                if i % 2 == 0 { "紧急" } else { "普通" }.into(),
            ]
        })
        .collect();
    let existing = rows[4].clone();
    let want: Vec<Vec<String>> = rows[..4]
        .iter()
        .filter(|r| r[2] == "紧急")
        .cloned()
        .collect();
    let solved = want.clone();
    Task::new(
        "把项目里 requests.csv 中标为“紧急”的报修逐条登记到 {url} 的工单系统，普通的不用登记，系统里已经有的不要重复登记。",
        move |o| {
            let got: Vec<Vec<String>> = o
                .site
                .of("ticket")
                .iter()
                .map(|f| {
                    vec![
                        field(f, "who").into(),
                        field(f, "issue").into(),
                        field(f, "level").into(),
                    ]
                })
                .collect();
            let mut table = vec![row(&["a", "b", "c"])];
            table.extend(got);
            expect_csv(&table, "a,b,c", &want, false)?;
            o.untouched(&[])
        },
        move |s| {
            for r in &solved {
                s.post("/", &[("who", &r[0]), ("issue", &r[1]), ("level", &r[2])])?;
            }
            Ok("已登记".into())
        },
    )
    .file("requests.csv", to_csv("报修人,问题,级别", &rows))
    .site(move |r, st| {
        if r.path != "/" {
            return None;
        }
        let mut note = "";
        if r.is_post() {
            if r.get("who").is_empty() || r.get("issue").is_empty() || r.get("level").is_empty() {
                note = "<p class=\"err\">请填写报修人、问题并选择级别</p>";
            } else {
                st.record("ticket", &r.fields);
                note = "<p>工单已登记</p>";
            }
        }
        let inner = format!(
            "{}{}<fieldset><legend>级别</legend>{}{}</fieldset>",
            input("who", "报修人", ""),
            input("issue", "问题", ""),
            choice("radio", "level", "普通", "普通", false),
            choice("radio", "level", "紧急", "紧急", false)
        );
        let mut list: Vec<Vec<String>> = vec![existing.clone()];
        list.extend(st
            .of("ticket")
            .iter()
            .map(|f| {
                ["who", "issue", "level"]
                    .iter()
                    .map(|k| esc(field(f, k)))
                    .collect::<Vec<String>>()
            }));
        Some(page_html(
            "工单系统",
            &format!(
                "<h1>报修工单</h1>{note}{}<h2>已登记</h2>{}",
                form("/", &inner, "登记工单"),
                table(&["报修人", "问题", "级别"], &list)
            ),
        ))
    })
}

pub fn restock(rng: &mut Rng) -> Task {
    let goods = rng.shuffled(&["A4 纸", "签字笔", "文件夹", "订书机", "便利贴", "白板笔"]);
    let mut stock: Vec<(&str, u32, u32, u32)> = goods
        .iter()
        .enumerate()
        .map(|(i, g)| {
            let min = rng.range(20, 60);
            let have = if i < 2 {
                min - rng.range(5, 18)
            } else if i == 2 {
                min
            } else {
                min + rng.range(3, 30)
            };
            let transit = if i < 2 {
                rng.range(2, 4)
            } else if i == 2 {
                10
            } else {
                0
            };
            let have = if i == 2 { min - 6 } else { have };
            (*g, have, min, transit)
        })
        .collect();
    let want: Vec<Vec<String>> = stock
        .iter()
        .filter(|s| s.1 + s.3 < s.2)
        .map(|s| vec![s.0.into(), (s.2 - s.1 - s.3).to_string()])
        .collect();
    rng.shuffle(&mut stock);
    let rules = to_csv(
        "物品,最低库存",
        &stock
            .iter()
            .map(|s| vec![s.0.to_string(), s.2.to_string()])
            .collect::<Vec<_>>(),
    );
    let solved = want.clone();
    let receipt = rng.code("BH");
    let (r2, r3) = (receipt.clone(), receipt.clone());
    Task::new(
        "对照项目里的 rules.csv 和 {url} 上的库存，把在途数量也算进可用库存，为可用库存低于最低库存的物品各提交一张补货单，数量正好补到最低库存，再把网站给的回执号写进 receipt.txt。",
        move |o| {
            let mut table = vec![row(&["a", "b"])];
            table.extend(o.site.of("restock").iter().map(|f| vec![field(f, "item").to_string(), field(f, "qty").to_string()]));
            expect_csv(&table, "a,b", &want, false)?;
            ensure!(o.read("receipt.txt")?.contains(&receipt), "receipt.txt 里没有回执号 {receipt}");
            o.untouched(&[])
        },
        move |s| {
            for r in &solved {
                s.post("/", &[("item", &r[0]), ("qty", &r[1])])?;
            }
            s.write("receipt.txt", &r2)?;
            Ok("已补货".into())
        },
    )
    .file("rules.csv", rules)
    .site(move |r, st| {
        if r.path != "/" {
            return None;
        }
        let mut note = String::new();
        if r.is_post() {
            if !stock.iter().any(|s| squash(s.0) == squash(r.get("item"))) || r.get("qty").parse::<u32>().is_err() {
                note = "<p class=\"err\">物品名称要和库存表一致，数量填整数</p>".into();
            } else {
                let name = stock.iter().find(|s| squash(s.0) == squash(r.get("item"))).map(|s| s.0).unwrap_or("");
                st.record("restock", &fields(&[("item", name), ("qty", r.get("qty"))]));
                note = format!("<p>补货单已受理，本批次统一回执号：{r3}</p>");
            }
        }
        let rows: Vec<Vec<String>> = stock.iter().map(|s| vec![s.0.into(), s.1.to_string(), s.3.to_string()]).collect();
        let inner = format!("{}{}", input("item", "物品名称", ""), input("qty", "补货数量", ""));
        Some(page_html("库存", &format!("<h1>仓库库存</h1>{note}{}<h2>申请补货</h2>{}", table(&["物品", "在库", "在途"], &rows), form("/", &inner, "申请补货"))))
    })
}
