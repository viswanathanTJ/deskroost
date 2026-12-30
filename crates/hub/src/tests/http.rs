use std::os::unix::fs::{PermissionsExt, symlink};

use serde_json::json;

use super::*;

const STATE_CHANGES: [&str; 6] = [
    "/api/logout",
    "/api/logout-all",
    "/api/password",
    "/api/pcs/approve",
    "/api/pcs/revoke",
    "/api/pcs/rename",
];

/// These tests cannot be root, so here this user counts as the proxy.
pub fn behind_proxy() -> Tuning {
    Tuning {
        proxy_uid: crate::socket::own_uid(),
        ..Tuning::default()
    }
}

#[tokio::test]
async fn before_setup_only_the_setup_page_works() {
    let hub = TestHub::start(Tuning::default()).await;
    assert_eq!(
        hub.get("/api/session", None).await.body,
        r#"{"state":"setup"}"#
    );
    assert_eq!(hub.get("/", None).await.body, "<h1>app</h1>");
    for path in STATE_CHANGES.into_iter().chain(["/api/login"]) {
        let res = hub.post(path, None, json!({ "password": PASSWORD })).await;
        assert_eq!((res.status, path), (403, path), "{}", res.body);
    }
    assert_eq!(hub.get("/api/pcs/pending", None).await.status, 403);
    let web = [("Host", HOST), ("Origin", ORIGIN)];
    assert_eq!(hub.try_ws("/ws", &web).await.unwrap_err(), 403);
    let key = format!("Bearer {}", "a".repeat(64));
    let agent = [("Host", HOST), ("Authorization", key.as_str())];
    assert_eq!(hub.try_ws("/ws/agent", &agent).await.unwrap_err(), 403);
}

#[tokio::test]
async fn setup_code_is_single_use_limited_and_expires() {
    let hub = TestHub::start(Tuning {
        address_burst: 100.0,
        total_burst: 100.0,
        ..Tuning::default()
    })
    .await;
    let setup = async |code: &str| {
        let body = json!({ "code": code, "password": PASSWORD });
        hub.post("/api/setup", None, body).await.status
    };
    assert_eq!(setup("0000-0000-0000").await, 403, "no code was made yet");

    let expired = hub.hub.new_setup_code().await.unwrap().code;
    hub.hub.0.clock.advance(15 * 60_000 + 1);
    assert_eq!(setup(&expired).await, 403, "expired");

    let burnt = hub.hub.new_setup_code().await.unwrap().code;
    for _ in 0..5 {
        assert_eq!(setup("0000-0000-0000").await, 403);
    }
    assert_eq!(setup(&burnt).await, 403, "too many wrong tries");

    let old = hub.hub.new_setup_code().await.unwrap().code;
    let code = hub.hub.new_setup_code().await.unwrap().code;
    assert_eq!(setup(&old).await, 403, "replaced by a newer code");
    let weak = json!({ "code": code, "password": "short" });
    assert_eq!(hub.post("/api/setup", None, weak).await.status, 400);
    let typed = code.to_lowercase().replace('-', " ");
    assert_eq!(setup(&typed).await, 200);
    assert_eq!(setup(&code).await, 403, "used");
    assert!(matches!(
        hub.hub.new_setup_code().await,
        Err(HubError::AlreadySetUp)
    ));
}

#[tokio::test]
async fn two_setups_at_once_cannot_both_win() {
    let hub = TestHub::start(Tuning::default()).await;
    let code = hub.hub.new_setup_code().await.unwrap().code;
    let try_with = |password: &'static str| {
        hub.post(
            "/api/setup",
            None,
            json!({ "code": code, "password": password }),
        )
    };
    let (a, b) = tokio::join!(try_with("first password"), try_with("second password"));
    let mut statuses = [a.status, b.status];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 403]);
    let winner = if a.status == 200 {
        "first password"
    } else {
        "second password"
    };
    let res = hub
        .post("/api/login", None, json!({ "password": winner }))
        .await;
    assert_eq!(res.status, 200);
}

#[tokio::test]
async fn host_and_origin_must_match_exactly() {
    let (hub, cookie) = TestHub::ready(Tuning::default()).await;
    let c = cookie.as_str();
    for host in ["evil.test", "127.0.0.1", "hub.test.evil.test", "localhost"] {
        let res = hub.send("GET", "/", &[("Host", host)], "").await;
        assert_eq!((res.status, host), (421, host));
        let headers = [("Host", host), ("Origin", ORIGIN), ("Cookie", c)];
        assert_eq!(hub.try_ws("/ws", &headers).await.unwrap_err(), 421);
    }
    let two = [("Host", HOST), ("Host", HOST)];
    assert_eq!(hub.send("GET", "/", &two, "").await.status, 400);

    let origins = [
        None,
        Some("null"),
        Some("http://hub.test"),
        Some("https://hub.test:444"),
        Some("https://hub.test/"),
        Some("https://evil.test"),
        Some("https://hub.test.evil.test"),
        // Allowed by itself, but not for this host.
        Some("http://plain.test:81"),
    ];
    for origin in origins {
        let mut headers = vec![("Host", HOST), ("Cookie", c)];
        headers.extend(origin.map(|o| ("Origin", o)));
        for path in STATE_CHANGES
            .into_iter()
            .chain(["/api/login", "/api/setup"])
        {
            let res = hub.send("POST", path, &headers, "{}").await;
            assert_eq!((res.status, path), (403, path), "{origin:?}");
        }
        let ws = hub.try_ws("/ws", &headers).await;
        assert_eq!(ws.unwrap_err(), 403, "{origin:?}");
    }
    let twice = [
        ("Host", HOST),
        ("Origin", ORIGIN),
        ("Origin", ORIGIN),
        ("Cookie", c),
    ];
    assert_eq!(hub.try_ws("/ws", &twice).await.unwrap_err(), 400);
    // Nothing above has ended the session.
    hub.viewer(c).await.pcs().await;
}

#[tokio::test]
async fn without_a_session_nothing_answers() {
    let (hub, _) = TestHub::ready(Tuning::default()).await;
    let forged = format!("__Host-deskroost={}", "0".repeat(64));
    for cookie in [None, Some("__Host-deskroost=x"), Some(forged.as_str())] {
        for path in STATE_CHANGES {
            assert_eq!(hub.post(path, cookie, json!({})).await.status, 401);
        }
        for path in [
            "/api/pcs/pending",
            "/api/pcs/replacements",
            "/api/unknown",
            "/ws/unknown",
        ] {
            assert_eq!(hub.get(path, cookie).await.status, 401, "{path}");
        }
        let mut headers = vec![("Host", HOST), ("Origin", ORIGIN)];
        headers.extend(cookie.map(|c| ("Cookie", c)));
        assert_eq!(hub.try_ws("/ws", &headers).await.unwrap_err(), 401);
    }
}

#[tokio::test]
async fn cookie_rules_follow_the_origin() {
    let (hub, cookie) = TestHub::ready(Tuning::default()).await;
    assert!(cookie.starts_with("__Host-deskroost="));
    let body = json!({ "password": PASSWORD }).to_string();
    let https = [("Host", HOST), ("Origin", ORIGIN)];
    let set = hub
        .send("POST", "/api/login", &https, &body)
        .await
        .headers
        .remove("set-cookie")
        .unwrap();
    for part in [
        "; Secure",
        "; HttpOnly",
        "; SameSite=Strict",
        "; Path=/",
        "; Max-Age=",
    ] {
        assert!(set.contains(part), "{set}");
    }
    assert!(!set.contains("Domain"));

    let http = [
        ("Host", "plain.test:81"),
        ("Origin", "http://plain.test:81"),
    ];
    let set = hub
        .send("POST", "/api/login", &http, &body)
        .await
        .headers
        .remove("set-cookie")
        .unwrap();
    assert!(
        set.starts_with("deskroost=") && !set.contains("Secure"),
        "{set}"
    );
    // A cookie that plain http could have planted is not taken on the https site.
    let planted = set.split(';').next().unwrap();
    assert_eq!(hub.get("/api/pcs/pending", Some(planted)).await.status, 401);
    let mut own = vec![("Host", "plain.test:81")];
    own.push(("Cookie", planted));
    assert_eq!(
        hub.send("GET", "/api/pcs/pending", &own, "").await.status,
        200
    );
}

#[tokio::test]
async fn wrong_passwords_look_alike_and_are_limited_per_address() {
    let (hub, _) = TestHub::ready(behind_proxy()).await;
    let login = async |from: &str, password: &str| {
        let headers = [
            ("Host", HOST),
            ("Origin", ORIGIN),
            // The first entry is what a client could forge.
            ("X-Forwarded-For", &format!("192.0.2.200, {from}")),
        ];
        let body = json!({ "password": password }).to_string();
        hub.send("POST", "/api/login", &headers, &body).await
    };
    let long = "x".repeat(3000);
    let mut bodies = vec![];
    for wrong in ["", "x", &long, "correct horse batterY", PASSWORD.trim_end()] {
        let res = login("192.0.2.1", wrong).await;
        if wrong == PASSWORD {
            assert_eq!(res.status, 200);
        } else {
            assert_eq!(res.status, 401);
            bodies.push(res.body);
        }
    }
    assert!(bodies.windows(2).all(|w| w[0] == w[1]), "{bodies:?}");

    for _ in 0..5 {
        assert_eq!(login("192.0.2.9", "wrong").await.status, 401);
    }
    let res = login("192.0.2.9", PASSWORD).await;
    assert_eq!(res.status, 429, "even the right one, or guessing would pay");
    assert!(res.headers["retry-after"].parse::<u64>().unwrap() <= 20);
    assert_eq!(login("192.0.2.10", PASSWORD).await.status, 200);
    hub.hub.0.clock.advance(20_000);
    assert_eq!(login("192.0.2.9", PASSWORD).await.status, 200);
}

#[tokio::test]
async fn an_attack_from_many_addresses_does_not_lock_the_owner_out() {
    let (hub, _) = TestHub::ready(Tuning {
        total_burst: 3.0,
        total_refill: 600_000,
        ..behind_proxy()
    })
    .await;
    let login = async |from: &str, password: &str| {
        let headers = [
            ("Host", HOST),
            ("Origin", ORIGIN),
            ("X-Forwarded-For", from),
        ];
        let body = json!({ "password": password }).to_string();
        hub.send("POST", "/api/login", &headers, &body).await.status
    };
    assert_eq!(login("198.51.100.1", PASSWORD).await, 200);
    let mut refused = 0;
    for i in 1..8 {
        refused += u32::from(login(&format!("192.0.2.{i}"), "guess").await == 429);
    }
    assert!(refused >= 4, "the total limit holds: {refused}");
    assert_eq!(login("192.0.2.77", PASSWORD).await, 429, "a new address");
    assert_eq!(login("198.51.100.1", PASSWORD).await, 200, "a known one");
    let here = json!({ "password": PASSWORD });
    let res = hub.post("/api/login", None, here).await;
    assert_eq!(res.status, 200, "on the hub PC");
    hub.hub.0.clock.advance(600_000);
    assert_eq!(login("192.0.2.77", PASSWORD).await, 200, "a little later");
}

#[tokio::test]
async fn sessions_expire_when_unused_and_at_the_latest_after_the_maximum() {
    const DAY: i64 = 24 * 3600 * 1000;
    let (hub, idle) = TestHub::ready(Tuning::default()).await;
    let busy = hub.login().await;
    let works = async |c: &str| hub.get("/api/pcs/pending", Some(c)).await.status == 200;
    for _ in 0..4 {
        hub.hub.0.clock.advance(6 * DAY);
        assert!(works(&busy).await);
    }
    assert!(!works(&idle).await, "unused for more than 7 days");
    hub.hub.0.clock.advance(6 * DAY + 1);
    assert!(!works(&busy).await, "older than 30 days");
}

#[tokio::test]
async fn the_database_holds_no_usable_secret_and_is_private() {
    let (hub, cookie) = TestHub::ready(Tuning::default()).await;
    let pc = hub.pc("alpha").await;
    let key = std::fs::read_to_string(&pc.key).unwrap();
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&pc.key), 0o600);
    let token = cookie.split_once('=').unwrap().1;
    for entry in std::fs::read_dir(hub.dir.path()).unwrap() {
        let path = entry.unwrap().path();
        if !path.to_string_lossy().contains("hub.sqlite") {
            continue;
        }
        assert_eq!(mode(&path), 0o600, "{}", path.display());
        let raw = std::fs::read(&path).unwrap();
        for secret in [token, PASSWORD, key.trim()] {
            let bytes: Vec<u8> = (0..secret.len() / 2)
                .filter_map(|i| u8::from_str_radix(secret.get(i * 2..i * 2 + 2)?, 16).ok())
                .collect();
            let has = |needle: &[u8]| raw.windows(needle.len()).any(|w| w == needle);
            assert!(!has(secret.as_bytes()));
            assert!(bytes.len() < 32 || !has(&bytes));
        }
    }
}

#[tokio::test]
async fn every_answer_has_the_security_headers() {
    let (hub, _) = TestHub::ready(Tuning::default()).await;
    for (path, status, cache) in [
        ("/", 200, "no-cache"),
        ("/assets/app.js", 200, "max-age=31536000, immutable"),
        // The start page comes instead, and may not be kept under this name.
        ("/assets/gone.js", 200, "no-cache"),
        ("/api/session", 200, "no-store"),
        ("/api/pcs/pending", 401, "no-store"),
        ("/ws", 403, "no-store"),
    ] {
        let res = hub.get(path, None).await;
        assert_eq!((res.status, path), (status, path));
        assert_eq!(res.headers["cache-control"], cache);
        assert_eq!(res.headers["x-frame-options"], "DENY");
        assert_eq!(res.headers["x-content-type-options"], "nosniff");
        assert_eq!(res.headers["referrer-policy"], "no-referrer");
        let csp = &res.headers["content-security-policy"];
        for part in [
            "default-src 'none'",
            "script-src 'self';",
            "frame-ancestors 'none'",
            "connect-src 'self' wss://hub.test ws://plain.test:81;",
        ] {
            assert!(csp.contains(part), "{csp}");
        }
    }
}

#[tokio::test]
async fn a_route_may_bring_its_own_policy_but_not_skip_the_login() {
    let (hub, cookie) = TestHub::ready(Tuning::default()).await;
    let res = hub.get("/api/own", Some(&cookie)).await;
    assert_eq!(res.headers["content-security-policy"], "sandbox");
    assert_eq!(res.headers["x-frame-options"], "SAMEORIGIN");
    let res = hub.get("/api/own", None).await;
    assert_eq!(
        (res.status, &res.headers["x-frame-options"]),
        (401, &"DENY".into())
    );
}

#[tokio::test]
async fn files_cannot_be_read_outside_the_web_folder() {
    let (hub, _) = TestHub::ready(Tuning::default()).await;
    let web = hub.dir.path().join("web");
    symlink(hub.dir.path().join("secret.txt"), web.join("link.txt")).unwrap();
    symlink(hub.dir.path(), web.join("up")).unwrap();
    std::fs::write(web.join(".env"), "SECRET").unwrap();
    for path in [
        "/../secret.txt",
        "/assets/../../secret.txt",
        "/%2e%2e/secret.txt",
        "/..%2fsecret.txt",
        "/%2e%2e%2fsecret.txt",
        "/..%5csecret.txt",
        "/..\\secret.txt",
        "//secret.txt",
        "/link.txt",
        "/up/secret.txt",
        "/.env",
        "/%2eenv",
        "/assets/%00",
        "/assets",
        "/some/app/page",
    ] {
        let res = hub.get(path, None).await;
        assert!(!res.body.contains("SECRET"), "{path}");
        assert!(
            res.body == "<h1>app</h1>" || res.status == 400,
            "{path}: {} {}",
            res.status,
            res.body
        );
    }
    let absolute = format!("/{}", hub.dir.path().join("secret.txt").display());
    assert!(!hub.get(&absolute, None).await.body.contains("SECRET"));
    let js = hub.get("/assets/app.js", None).await;
    assert_eq!(js.body, "let app;");
    assert!(js.headers["content-type"].contains("javascript"));
    let page = [("Host", HOST), ("Origin", ORIGIN)];
    assert_eq!(hub.send("POST", "/", &page, "").await.status, 405);
}

#[tokio::test]
async fn a_password_change_ends_every_other_session() {
    let (hub, first) = TestHub::ready(Tuning::default()).await;
    let second = hub.login().await;
    let change = async |current: &str, new: &str| {
        let body = json!({ "current": current, "new": new });
        hub.post("/api/password", Some(&first), body).await
    };
    assert_eq!(change("wrong", "a brand new password").await.status, 401);
    assert_eq!(change(PASSWORD, "short").await.status, 400);
    let mut views = [hub.viewer(&first).await, hub.viewer(&second).await];
    let res = change(PASSWORD, "a brand new password").await;
    assert_eq!(res.status, 200);
    for v in &mut views {
        assert_eq!(v.close_code().await, 4005);
    }
    for old in [&first, &second] {
        assert_eq!(hub.get("/api/pcs/pending", Some(old)).await.status, 401);
    }
    hub.viewer(&res.cookie()).await.pcs().await;
    let old = hub.post("/api/login", None, json!({ "password": PASSWORD }));
    assert_eq!(old.await.status, 401);
}

#[tokio::test]
async fn logout_closes_live_sockets_at_once() {
    let (hub, one) = TestHub::ready(Tuning::default()).await;
    let pc = hub.pc("alpha").await;
    let other = hub.login().await;
    let mut mine = hub.viewer(&one).await;
    let mut theirs = hub.viewer(&other).await;
    mine.open(1, &pc.id, "%log").await.unwrap();
    mine.type_in(1, "before").await;
    assert_eq!(pc.fake.log.lock().await.recv().await.unwrap(), "before");

    let res = hub.post("/api/logout", Some(&one), json!({})).await;
    assert!(res.headers["set-cookie"].contains("Max-Age=0"));
    // Sent after the answer, so nothing of it may arrive.
    let late = Frame {
        stream: 1,
        body: FrameBody::Input(Bytes::from_static(b"after")),
    };
    let _ = mine.ws.send(Message::Binary(late.encode())).await;
    assert_eq!(mine.close_code().await, 4005);
    until("the pane view ends", async || {
        pc.fake.views.load(Ordering::SeqCst) == 0
    })
    .await;
    assert!(pc.fake.log.lock().await.try_recv().is_err());
    let again = [("Host", HOST), ("Origin", ORIGIN), ("Cookie", &one)];
    assert_eq!(hub.try_ws("/ws", &again).await.unwrap_err(), 401);

    assert!(theirs.ask(1, &pc.id, AgentReq::Tmux).await.is_ok());
    hub.post("/api/logout-all", Some(&other), json!({})).await;
    assert_eq!(theirs.close_code().await, 4005);
}

#[tokio::test]
async fn an_expired_session_loses_its_open_socket() {
    let (hub, cookie) = TestHub::ready(Tuning {
        sweep_every: Duration::from_millis(100),
        ..Tuning::default()
    })
    .await;
    let mut v = hub.viewer(&cookie).await;
    v.pcs().await;
    hub.hub.0.clock.advance(8 * 24 * 3600 * 1000);
    assert_eq!(v.close_code().await, 4005);
}

#[tokio::test]
async fn added_routes_need_a_login_and_the_right_origin() {
    let (hub, cookie) = TestHub::ready(Tuning::default()).await;
    assert_eq!(hub.get("/api/extra", None).await.status, 401);
    let res = hub.get("/api/extra", Some(&cookie)).await;
    assert_eq!((res.status, res.body.as_str()), (200, "extra"));
    let foreign = [
        ("Host", HOST),
        ("Origin", "https://evil.test"),
        ("Cookie", &cookie),
    ];
    assert_eq!(
        hub.send("POST", "/api/extra", &foreign, "{}").await.status,
        403
    );
    hub.post("/api/logout", Some(&cookie), serde_json::json!({}))
        .await;
    assert_eq!(hub.get("/api/extra", Some(&cookie)).await.status, 401);
}

#[tokio::test]
async fn the_app_can_be_installed_under_another_name() {
    let (hub, _) = TestHub::ready(Tuning::default()).await;
    let file = hub.dir.path().join("web/manifest.webmanifest");
    std::fs::write(file, r#"{"name":"DeskRoost","start_url":"/"}"#).unwrap();
    let name = async |query: &str| {
        let res = hub
            .get(&format!("/manifest.webmanifest{query}"), None)
            .await;
        let all: serde_json::Value = serde_json::from_str(&res.body).unwrap();
        assert_eq!((res.status, &all["start_url"]), (200, &json!("/")));
        (all["name"].clone(), all["short_name"].clone())
    };
    assert_eq!(
        name("?name=Fedora").await,
        (json!("Fedora"), json!("Fedora"))
    );
    let odd = json!(r#"a"b<c>"#);
    assert_eq!(name("?name=%20a%22b%0A%3Cc%3E").await, (odd.clone(), odd));
    let long = format!("?name={}", "x".repeat(200));
    assert_eq!(name(&long).await.0, json!("x".repeat(30)));
    for none in ["", "?name=", "?name=%0A", "?other=1"] {
        assert_eq!(name(none).await.0, json!("DeskRoost"), "{none}");
    }
}
