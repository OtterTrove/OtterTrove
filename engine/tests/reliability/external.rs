use super::*;
use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use reqwest::{Client, RequestBuilder};
use rmcp::{
    ServiceExt as McpServiceExt,
    model::CallToolRequestParams,
    transport::{
        StreamableHttpClientTransport, streamable_http_client::StreamableHttpClientTransportConfig,
    },
};
use serde_json::Value;
use std::time::Duration;

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}
fn config(port: u16) -> Value {
    json!({"http":true,"mcp":true,"remote":false,"port":port,"require_key":true,"require_local_key":true})
}
async fn admin(app: &App, method: &str, path: &str, body: Value, expected: u16) -> Value {
    let req = Request::builder()
        .method(method)
        .uri(format!("/api/v1/external-access{path}"))
        .header("host", "localhost")
        .header("authorization", "Bearer test-token")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = api::router(app.clone(), app.data.clone())
        .oneshot(req)
        .await
        .unwrap();
    let code = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    assert_eq!(
        code.as_u16(),
        expected,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    }
}
async fn change(app: &App, config: &Value, expected: u16) {
    let state = admin(app, "GET", "", Value::Null, 200).await;
    admin(
        app,
        "PUT",
        "",
        json!({"config":config,"revision":state["revision"]}),
        expected,
    )
    .await;
}
async fn request(r: RequestBuilder, expected: u16) -> Value {
    let result = r.send().await.unwrap();
    let status = result.status().as_u16();
    let text = result.text().await.unwrap();
    assert_eq!(status, expected, "{text}");
    serde_json::from_str(&text).unwrap_or(Value::Null)
}
async fn start(f: &Fixture) -> (Client, String, String, Value) {
    let port = free_port();
    let state = admin(&f.app, "GET", "", Value::Null, 200).await;
    assert!(state["address"].is_null());
    assert_eq!(state["config"]["http"], false);
    assert_eq!(state["config"]["mcp"], false);
    let key = admin(&f.app, "POST", "/keys", json!({"name":"test"}), 201).await;
    let key_value = key["key"].as_str().unwrap().to_owned();
    let config = config(port);
    change(&f.app, &config, 200).await;
    let c = Client::builder()
        .timeout(Duration::from_secs(10))
        // Rebinding the same port invalidates connections held by the old listener.
        .pool_max_idle_per_host(0)
        .no_proxy()
        .build()
        .unwrap();
    (c, format!("http://127.0.0.1:{port}"), key_value, config)
}
#[tokio::test]
async fn authentication_listener_restart_revocation_and_isolation() {
    let f = Fixture::new("copy").await;
    let (c, base, key, mut cfg) = start(&f).await;
    let url = format!("{base}/v1/health");
    request(c.get(&url), 401).await;
    request(c.get(&url).bearer_auth("test-token"), 401).await;
    request(
        c.get(&url)
            .header("cookie", "ottertrove_session=test-token"),
        401,
    )
    .await;
    request(c.get(&url).bearer_auth(&key), 200).await;
    request(c.get(&url).header("X-API-Key", &key), 200).await;
    request(
        c.get(&url)
            .header("origin", "https://bad.invalid")
            .bearer_auth(&key),
        403,
    )
    .await;
    request(
        c.get(&url).header("host", "bad.invalid").bearer_auth(&key),
        403,
    )
    .await;
    request(c.get(&url).bearer_auth(&key).header("x-api-key", &key), 401).await;
    request(c.get(format!("{url}?api_key=fake")).bearer_auth(&key), 400).await;
    for path in [
        "/api/v1/external-access",
        "/v1/settings",
        "/v1/directories",
        "/v1/backup",
        "/v1/shutdown",
        "/v1/library-movies/test/videos/test",
    ] {
        request(c.get(format!("{base}{path}")).bearer_auth(&key), 404).await;
    }
    let req = Request::builder()
        .uri("/api/v1/external-access")
        .header("host", "localhost")
        .header("authorization", format!("Bearer {key}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        api::router(f.app.clone(), f.app.data.clone())
            .oneshot(req)
            .await
            .unwrap()
            .status(),
        401
    );
    let other = admin(&f.app, "POST", "/keys", json!({"name":"other"}), 201).await;
    let state = admin(&f.app, "GET", "", Value::Null, 200).await;
    assert!(!state.to_string().contains(&key) && state["keys"][0]["last_used_at"].is_number());
    assert!(
        !String::from_utf8_lossy(
            &fs::read(f.app.data.join("secrets/external-access.json")).unwrap()
        )
        .contains(&key)
    );
    let id = state["keys"][0]["id"].as_str().unwrap();
    let mut tx = f.app.db.begin().await.unwrap();
    db::event(&mut tx, None, "first", json!({})).await.unwrap();
    let last: i64 = sqlx::query_scalar("SELECT max(id) FROM events")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    db::event(&mut tx, None, "second", json!({})).await.unwrap();
    tx.commit().await.unwrap();
    let mut stream = c
        .get(format!("{base}/v1/events?after=0"))
        .header("Last-Event-ID", last)
        .bearer_auth(&key)
        .send()
        .await
        .unwrap();
    assert_eq!(stream.status(), 200);
    let mut frame = Vec::new();
    while !frame.windows(2).any(|w| w == b"\n\n") {
        frame.extend_from_slice(&stream.chunk().await.unwrap().unwrap());
    }
    let event = std::str::from_utf8(&frame).unwrap();
    assert!(
        event.contains("second") && !event.contains("first"),
        "{event}"
    );
    admin(&f.app, "DELETE", &format!("/keys/{id}"), Value::Null, 204).await;
    tokio::time::timeout(Duration::from_secs(3), async {
        while stream.chunk().await.unwrap().is_some() {}
    })
    .await
    .unwrap();
    request(c.get(&url).bearer_auth(&key), 401).await;
    let other = other["key"].as_str().unwrap();
    request(c.get(&url).bearer_auth(other), 200).await;
    let blocked = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut bad = cfg.clone();
    bad["port"] = json!(blocked.local_addr().unwrap().port());
    change(&f.app, &bad, 409).await;
    request(c.get(&url).bearer_auth(other), 200).await;
    cfg["require_local_key"] = json!(false);
    cfg["mcp"] = json!(false);
    change(&f.app, &cfg, 200).await;
    request(c.get(&url), 200).await;
    request(c.post(format!("{base}/mcp")), 404).await;
    request(c.get(&url).header("forwarded", "for=127.0.0.1"), 403).await;
    cfg["remote"] = json!(true);
    change(&f.app, &cfg, 200).await;
    request(c.get(&url).header("x-forwarded-for", "127.0.0.1"), 401).await;
    request(c.get(&url).header("via", "proxy").bearer_auth(other), 200).await;
    cfg["require_key"] = json!(false);
    change(&f.app, &cfg, 400).await;
    cfg["remote"] = json!(false);
    cfg["port"] = json!(free_port());
    change(&f.app, &cfg, 200).await;
    let new = format!("http://127.0.0.1:{}/v1/health", cfg["port"]);
    request(c.get(&new), 200).await;
    assert!(c.get(&url).send().await.is_err());
    f.app.external.shutdown().await;
    let mut restarted = f.app.clone();
    restarted.external = Default::default();
    restarted.external.start(&restarted).await;
    request(c.get(&new), 200).await;
    cfg["require_key"] = json!(true);
    cfg["require_local_key"] = json!(true);
    change(&restarted, &cfg, 200).await;
    request(c.get(&new).bearer_auth(other), 200).await;
    request(c.get(&new).bearer_auth(&key), 401).await;
    for _ in 0..19 {
        request(c.get(&new), 401).await;
    }
    request(c.get(&new), 429).await;
    cfg["http"] = json!(false);
    change(&restarted, &cfg, 200).await;
    restarted.external.shutdown().await;
    assert!(c.get(&new).send().await.is_err());
}

async fn media_fixture() -> Fixture {
    let mut f = Fixture::empty().await;
    fs::write(
        Path::new(&f.library.root).join("ABC-123.mp4"),
        b"isolated video",
    )
    .unwrap();
    let script = f._temp.path().join("fake.py");
    fs::write(&script,r#"import json,sys
for line in sys.stdin:
    req=json.loads(line)
    print(json.dumps({"jsonrpc":"2.0","protocol_version":2,"id":req["id"],"result":{"status":"ok","data":{"title":"Fixture title"}}}),flush=True)
"#).unwrap();
    f.app.worker = worker::Pool::new(
        std::env::var("OTTERTROVE_TEST_PYTHON").unwrap_or_else(|_| "python".into()),
        script,
    );
    let (_, mut s) = db::settings(&f.app.db).await.unwrap();
    s.sources = vec!["avwiki".into()];
    s.source_options.clear();
    sqlx::query("UPDATE settings SET value=?")
        .bind(json!(s).to_string())
        .execute(&f.app.db)
        .await
        .unwrap();
    f
}
async fn done(f: &Fixture, job: &Value) {
    let job = finished(&f.app, job["job_id"].as_str().unwrap()).await;
    assert_eq!(job.status, "succeeded", "{:?}", job.error);
}
#[tokio::test]
async fn http_full_workflow_and_settings() {
    let f = media_fixture().await;
    let (c, base, key, _) = start(&f).await;
    let runner = tokio::spawn(scheduler::run(f.app.clone()));
    let url = format!("{base}/v1");
    let get = |path: &str| c.get(format!("{url}/{path}")).bearer_auth(&key);
    let post = |path: &str| c.post(format!("{url}/{path}")).bearer_auth(&key);
    let put = |path: &str| c.put(format!("{url}/{path}")).bearer_auth(&key);
    let doc = request(get("openapi.json"), 200).await;
    assert_eq!(doc, api::external::contract());
    assert!(
        doc["paths"]
            .as_object()
            .unwrap()
            .keys()
            .all(|p| p.starts_with("/v1/") && !p.contains("credentials"))
    );
    let mut settings = request(get("organization-settings"), 200).await;
    assert!(settings.get("proxy").is_none() && settings.get("translation").is_none());
    settings["mode"] = json!("move");
    settings["skip_source_verification"] = json!(true);
    settings["output_rules"] = json!([{"name":"Test","mode":"any","conditions":[{"field":"year","value":"2020"}],"enabled":true,"media_library_id":f.library.id}]);
    request(put("organization-settings").json(&settings), 200).await;
    request(put("organization-settings").json(&settings), 409).await;
    assert_eq!(db::settings(&f.app.db).await.unwrap().1.mode, "move");
    assert!(
        db::settings(&f.app.db)
            .await
            .unwrap()
            .1
            .skip_source_verification
    );
    let identified = request(
        post("identify").json(&json!({"filenames":["ABC-123.mp4"]})),
        200,
    )
    .await;
    assert_eq!(identified["identifiers"][0], "ABC-123");
    let job = |k: &str, b: Value| post("jobs").header("Idempotency-Key", k).json(&b);
    let scan = json!({"kind":"scan","library_id":f.library.id});
    let result = request(job("scan", scan.clone()), 202).await;
    assert_eq!(request(job("scan", scan), 202).await, result);
    done(&f, &result).await;
    let listing = request(get("media?q=ABC&offset=0&limit=1"), 200).await;
    let id = listing["items"][0]["id"].as_str().unwrap();
    let scrape = json!({"kind":"scrape","media_ids":[id]});
    request(job("scan", scrape.clone()), 400).await;
    done(&f, &request(job("scrape", scrape), 202).await).await;
    let detail = request(get(&format!("media/{id}")), 200).await;
    assert_eq!(detail["media"]["metadata"]["title"], "Fixture title");
    let revision = &detail["media"]["revision"];
    let review = |fields: Value| {
        put(&format!("media/{id}/review")).json(&json!({"revision":revision,"fields":fields}))
    };
    request(review(json!({"cover":"http://127.0.0.1/"})), 400).await;
    request(review(json!({"title":"Reviewed"})), 200).await;
    request(review(json!({"title":"Old"})), 409).await;
    let plan = request(post(&format!("media/{id}/plans")), 201).await;
    let plan_id = plan["id"].as_str().unwrap();
    let operation = json!({"kind":"organize","plan_id":plan_id});
    request(job("apply", operation.clone()), 400).await;
    request(post(&format!("plans/{plan_id}/confirm")), 200).await;
    let result = request(job("apply", operation.clone()), 202).await;
    done(&f, &result).await;
    assert_eq!(request(job("apply", operation), 202).await, result);
    let journal = request(get(&format!("plans/{plan_id}/journal")), 200).await;
    assert!(!journal["operations"].as_array().unwrap().is_empty());
    assert_eq!(
        fs::read(plan["operations"][0]["target"].as_str().unwrap()).unwrap(),
        b"isolated video"
    );
    assert!(!Path::new(&f.library.root).join("ABC-123.mp4").exists());
    f.app.stop.cancel();
    runner.await.unwrap().unwrap();
    f.app.external.shutdown().await;
}

#[tokio::test]
async fn sdk_mcp_full_workflow_and_initialize_handshake() {
    let f = media_fixture().await;
    let (c, base, key, mut cfg) = start(&f).await;
    let runner = tokio::spawn(scheduler::run(f.app.clone()));
    cfg["http"] = json!(false);
    change(&f.app, &cfg, 200).await;
    request(c.get(format!("{base}/v1/health")).bearer_auth(&key), 404).await;
    let url = format!("{base}/mcp");
    let version = rmcp::model::ProtocolVersion::LATEST_WITH_INITIALIZE.to_string();
    let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":version,"capabilities":{},"clientInfo":{"name":"fixture","version":"1"}}});
    request(c.post(&url).json(&init), 401).await;
    let response = request(
        c.post(&url)
            .header("accept", "application/json, text/event-stream")
            .header("x-api-key", &key)
            .json(&init),
        200,
    )
    .await;
    assert_eq!(
        response["result"]["protocolVersion"], version,
        "{response}"
    );
    let client = ()
        .serve(StreamableHttpClientTransport::from_config(
            StreamableHttpClientTransportConfig::with_uri(url).auth_header(key),
        ))
        .await
        .unwrap();
    let tools = client.list_all_tools().await.unwrap();
    assert_eq!(tools.len(), 34);
    assert!(
        tools
            .iter()
            .all(|t| t.input_schema["type"] == "object" && t.annotations.is_some())
    );
    let call = |name: &'static str, args: Value| {
        client.call_tool(
            CallToolRequestParams::new(name).with_arguments(args.as_object().unwrap().clone()),
        )
    };
    macro_rules! tool {
        ($name:literal,$args:tt) => {{
            let result = call($name, json!($args)).await.unwrap();
            assert_ne!(
                result.is_error,
                Some(true),
                "{:?}",
                result.structured_content
            );
            result.structured_content.unwrap()
        }};
    }
    assert_eq!(
        call("execute_plan", json!({})).await.unwrap().is_error,
        Some(true)
    );
    let dirs = tool!("list_work_directories", {});
    let scan =
        tool!("scan_directory",{"library_id":dirs["items"][0]["id"],"idempotency_key":"scan"});
    done(&f, &scan).await;
    let media = tool!("search_media",{"phase":"unscraped"});
    let id = &media["items"][0]["id"];
    let job = tool!("scrape_media",{"media_ids":[id],"idempotency_key":"scrape"});
    done(&f, &job).await;
    let detail = tool!("get_media",{"media_id":id});
    assert_eq!(detail["media"]["metadata"]["title"], "Fixture title");
    tool!("update_metadata",{"media_id":id,"body":{"revision":detail["media"]["revision"],"fields":{"title":"Reviewed"}}});
    let plan = tool!("create_plan",{"media_id":id});
    tool!("confirm_plan",{"plan_id":plan["id"]});
    let job = tool!("execute_plan",{"plan_id":plan["id"],"idempotency_key":"apply"});
    done(&f, &job).await;
    let done = tool!("get_job",{"job_id":job["job_id"]});
    assert_eq!(done["job"]["status"], "succeeded");
    assert_eq!(
        fs::read(plan["operations"][0]["target"].as_str().unwrap()).unwrap(),
        b"isolated video"
    );
    assert!(Path::new(&f.library.root).join("ABC-123.mp4").exists());
    client.cancel().await.unwrap();
    f.app.stop.cancel();
    runner.await.unwrap().unwrap();
    f.app.external.shutdown().await;
}

#[tokio::test]
async fn http_and_mcp_share_advanced_library_search_and_selection() {
    use ottertrove_engine::library_index;

    let f = Fixture::empty().await;
    for (name, date, actor, score, plot) in [
        ("A", "2024-02-29", "Ada", "8.5", "示例 线索"),
        ("B", "2024-02-02", "Bea", "9", "示例 线索"),
        ("C", "2024-02-09", "Blocked", "9", "示例 线索"),
        ("D", "2024", "Ada", "9", "示例 线索"),
        ("E", "2024-03", "Other", "6", "幕后 花絮"),
    ] {
        let directory = Path::new(&f.output).join(name);
        fs::create_dir(&directory).unwrap();
        fs::write(directory.join("sample.mkv"), b"synthetic movie").unwrap();
        fs::write(
            directory.join("movie.nfo"),
            format!("<movie><title>测试片 {name}</title><premiered>{date}</premiered><actor><name>{actor}</name></actor><rating>{score}</rating><plot>{plot}</plot></movie>"),
        ).unwrap();
    }
    let index = library_index::queue(&f.app, &f.library.id, &id())
        .await
        .unwrap();
    let index_job: Job = sqlx::query_as("SELECT * FROM jobs WHERE id=?")
        .bind(index)
        .fetch_one(&f.app.db)
        .await
        .unwrap();
    let settings = db::settings(&f.app.db).await.unwrap().1;
    library_index::execute(&f.app, &index_job, &f.library.id, &settings)
        .await
        .unwrap();

    let (http, base, key, _) = start(&f).await;
    let movies_url = format!("{base}/v1/library-movies");
    let values_url = format!("{base}/v1/library-filter-values");
    let jobs_url = format!("{base}/v1/jobs");
    let schema = request(
        http.get(format!("{base}/v1/openapi.json"))
            .bearer_auth(&key),
        200,
    )
    .await;
    assert!(schema["paths"]["/v1/library-filter-values"]["get"].is_object());
    assert!(
        schema["paths"]["/v1/library-movies"]["get"]["parameters"]
            .as_array()
            .unwrap()
            .iter()
            .any(|param| param["name"] == "filter_expr"
                && param["description"]
                    .as_str()
                    .unwrap()
                    .contains("YYYY-MM-DD"))
    );
    request(http.get(&values_url).query(&[("field", "actor")]), 401).await;

    let mcp = ()
        .serve(StreamableHttpClientTransport::from_config(
            StreamableHttpClientTransportConfig::with_uri(format!("{base}/mcp"))
                .auth_header(key.clone()),
        ))
        .await
        .unwrap();
    let tools = mcp.list_all_tools().await.unwrap();
    for (name, field) in [
        ("search_library", "filter_expr"),
        ("suggest_library_filter_values", "field"),
        ("rescrape_library", "selection"),
    ] {
        let tool = tools.iter().find(|tool| tool.name == name).unwrap();
        assert!(tool.input_schema["properties"][field].is_object());
    }
    let call = |name: &'static str, args: Value| {
        mcp.call_tool(
            CallToolRequestParams::new(name).with_arguments(args.as_object().unwrap().clone()),
        )
    };
    let search = |expression: &str, offset: usize| json!({"library_id": f.library.id, "q": "测试片", "filter_expr": expression, "offset": offset, "limit": 1});
    let expression = "发行日期:2024-02 且 (演员:Ada 或 评分>=8) 且 非 (演员:Blocked 或 简介~花絮) 且 简介~\"示例 线索\"";
    let mut ids = Vec::new();
    for (offset, name) in ["测试片 A", "测试片 B"].into_iter().enumerate() {
        let args = search(expression, offset);
        let result = request(http.get(&movies_url).bearer_auth(&key).query(&args), 200).await;
        let tool = call("search_library", args).await.unwrap();
        assert_ne!(tool.is_error, Some(true));
        assert_eq!(tool.structured_content.unwrap(), result);
        assert_eq!(result["total"], 2);
        assert_eq!(result["items"][0]["title"], name);
        ids.push(result["items"][0]["id"].as_str().unwrap().to_owned());
    }
    for (expression, total) in [
        ("premiered:2024", 5),
        ("premiered:2024-03", 1),
        ("premiered:2024-02-29", 1),
        ("premiered<2024-03", 3),
    ] {
        let args = search(expression, 0);
        let result = request(http.get(&movies_url).bearer_auth(&key).query(&args), 200).await;
        let tool = call("search_library", args).await.unwrap();
        assert_eq!(tool.structured_content.unwrap(), result);
        assert_eq!(result["total"], total, "{expression}");
    }
    for expression in ["发行日期:2024-02-30", "评分:fff"] {
        let args = search(expression, 0);
        let error = request(http.get(&movies_url).bearer_auth(&key).query(&args), 400).await;
        let tool = call("search_library", args).await.unwrap();
        assert_eq!(tool.is_error, Some(true));
        assert_eq!(tool.structured_content.unwrap(), error);
    }

    let args = json!({"field": "演员", "library_id": f.library.id, "q": "ad"});
    let values = request(http.get(&values_url).bearer_auth(&key).query(&args), 200).await;
    assert_eq!(values, json!(["Ada"]));
    let suggestions = call("suggest_library_filter_values", args).await.unwrap();
    assert_eq!(
        suggestions.structured_content.unwrap(),
        json!({"items": values})
    );
    let invalid_field = json!({"field":"year"});
    let error = request(
        http.get(&values_url)
            .bearer_auth(&key)
            .query(&invalid_field),
        400,
    )
    .await;
    let tool = call("suggest_library_filter_values", invalid_field)
        .await
        .unwrap();
    assert_eq!(tool.is_error, Some(true));
    assert_eq!(tool.structured_content.unwrap(), error);

    let selection = json!({
        "type":"filter", "library_id": f.library.id, "q":"测试片", "filter_expr":expression,
        "count":2, "excluded_movie_ids":[ids[0]]
    });
    let http_job = request(
        http.post(&jobs_url)
            .bearer_auth(&key)
            .header("Idempotency-Key", "advanced-filter-http")
            .json(&json!({"kind":"rescrape_library", "mode":"nfo", "selection":selection})),
        202,
    )
    .await;
    let mcp_job = call(
        "rescrape_library",
        json!({"mode":"nfo", "selection":selection, "idempotency_key":"advanced-filter-mcp"}),
    )
    .await
    .unwrap();
    assert_ne!(mcp_job.is_error, Some(true));
    for job in [http_job, mcp_job.structured_content.unwrap()] {
        let result = request(
            http.get(format!("{jobs_url}/{}", job["job_id"].as_str().unwrap()))
                .bearer_auth(&key),
            200,
        )
        .await;
        assert_eq!(
            result["job"]["payload"]["selection"],
            json!({"type":"movies","movie_ids":[ids[1]]})
        );
        assert_eq!(result["job"]["status"], "queued");
    }
    mcp.cancel().await.unwrap();
    f.app.external.shutdown().await;
}

#[tokio::test]
async fn outside_rules_and_existing_jobs_cannot_escape() {
    let f = Fixture::new("copy").await;
    let (c, base, key, _) = start(&f).await;
    let outside = f._temp.path().join("other");
    fs::create_dir(&outside).unwrap();
    let (_, mut s) = db::settings(&f.app.db).await.unwrap();
    s.output_rules=serde_json::from_value(json!([{"name":"custom","enabled":true,"mode":"all","conditions":[{"field":"genre","value":"Test"}],"path":outside.canonicalize().unwrap()}])).unwrap();
    sqlx::query("UPDATE settings SET value=?")
        .bind(json!(s).to_string())
        .execute(&f.app.db)
        .await
        .unwrap();
    let settings = format!("{base}/v1/organization-settings");
    let mut rules = request(c.get(&settings).bearer_auth(&key), 200).await;
    assert!(rules["output_rules"][0]["media_library_id"].is_null());
    assert!(rules["output_rules"][0].get("path").is_none());
    let put = |b: &Value| c.put(&settings).bearer_auth(&key).json(b);
    let mut changed = rules.clone();
    changed["output_rules"][0]["media_library_id"] = json!(f.library.id);
    request(put(&changed), 400).await;
    changed["output_rules"] = json!([]);
    request(put(&changed), 400).await;
    changed["proxy"] = json!("http://127.0.0.1");
    let error = request(put(&changed), 422).await;
    assert_eq!(error["error"]["code"], 422);
    rules["nfo"] = json!(true);
    request(put(&rules), 200).await;
    let post = |p: String| c.post(format!("{base}/v1/{p}")).bearer_auth(&key);
    request(post(format!("media/{}/plans", f.media)), 400).await;
    let plan = organize::create(&f.app, &f.media).await.unwrap();
    request(post(format!("plans/{}/confirm", plan.id)), 400).await;
    organize::confirm(&f.app, &plan.id).await.unwrap();
    let req = JobRequest::Organize { plan_id: plan.id };
    request(
        post("jobs".into())
            .header("idempotency-key", "not-allowed")
            .json(&req),
        400,
    )
    .await;
    let (job, _) = scheduler::submit(&f.app, req, "internal").await.unwrap();
    sqlx::query("UPDATE jobs SET status='failed' WHERE id=?")
        .bind(&job)
        .execute(&f.app.db)
        .await
        .unwrap();
    request(post(format!("jobs/{job}/retry")), 400).await;
    assert_eq!(fs::read_dir(outside).unwrap().count(), 0);
    f.app.external.shutdown().await;
}

#[tokio::test]
async fn queued_external_execution_revalidates_after_restore() {
    let f = Fixture::new("copy").await;
    let (c, base, key, _) = start(&f).await;
    let draft = organize::create(&f.app, &f.media).await.unwrap();
    organize::confirm(&f.app, &draft.id).await.unwrap();
    let submit = c
        .post(format!("{base}/v1/jobs"))
        .bearer_auth(&key)
        .header("idempotency-key", "registered")
        .json(&JobRequest::Organize {
            plan_id: draft.id.clone(),
        });
    let result = request(submit, 202).await;
    // Model a restored database whose directory registrations no longer match its queue.
    sqlx::query("DELETE FROM media_libraries")
        .execute(&f.app.db)
        .await
        .unwrap();
    let runner = tokio::spawn(scheduler::run(f.app.clone()));
    let job = finished(&f.app, result["job_id"].as_str().unwrap()).await;
    assert_eq!(job.status, "needs_attention");
    assert!(job.error.unwrap().contains("工作台"));
    assert!(
        draft
            .operations
            .iter()
            .all(|op| !Path::new(&op.target).exists())
    );
    f.app.stop.cancel();
    runner.await.unwrap().unwrap();
    f.app.external.shutdown().await;
}

#[tokio::test]
async fn startup_conflict_is_visible_and_retryable() {
    let f = Fixture::new("copy").await;
    let (c, base, key, cfg) = start(&f).await;
    f.app.external.shutdown().await;
    let port = cfg["port"].as_u64().unwrap() as u16;
    let blocked = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
    let mut app = f.app.clone();
    app.external = Default::default();
    app.external.start(&app).await;
    let status = admin(&app, "GET", "", Value::Null, 200).await;
    assert!(status["address"].is_null() && status["error"].is_string());
    drop(blocked);
    change(&app, &cfg, 200).await;
    request(c.get(format!("{base}/v1/health")).bearer_auth(key), 200).await;
    app.external.shutdown().await;
}

#[tokio::test]
async fn draft_rechecks_settings_conflicts_and_source_before_confirmation() {
    let f = Fixture::new("copy").await;
    let (c, base, key, _) = start(&f).await;
    let create = || {
        c.post(format!("{base}/v1/media/{}/plans", f.media))
            .bearer_auth(&key)
    };
    let confirm = |p: &Value| {
        c.post(format!(
            "{base}/v1/plans/{}/confirm",
            p["id"].as_str().unwrap()
        ))
        .bearer_auth(&key)
    };
    let first = request(create(), 201).await;
    let url = format!("{base}/v1/organization-settings");
    let mut settings = request(c.get(&url).bearer_auth(&key), 200).await;
    settings["mode"] = json!("move");
    request(c.put(url).bearer_auth(&key).json(&settings), 200).await;
    request(confirm(&first), 400).await;

    let plan = request(create(), 201).await;
    let op = &plan["operations"][0];
    let target = Path::new(op["target"].as_str().unwrap());
    let source = Path::new(op["source"].as_str().unwrap());
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::write(target, b"occupied").unwrap();
    request(confirm(&plan), 400).await;
    assert_eq!(fs::read(target).unwrap(), b"occupied");
    fs::remove_file(target).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(source, target).unwrap();
        let error = request(create(), 400).await;
        assert!(
            error["error"]["message"]
                .as_str()
                .unwrap()
                .contains("符号链接")
        );
        fs::remove_file(target).unwrap();
    }
    fs::write(source, b"changed").unwrap();
    request(confirm(&plan), 400).await;
    assert!(!target.exists());
    f.app.external.shutdown().await;
}
