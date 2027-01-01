use ottertrove_engine::{App, api, db, model::*, organize, scheduler, worker};
use serde_json::json;
use std::{fs, path::Path, sync::Arc};
use tokio::sync::{Mutex, Notify};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

#[path = "reliability/external.rs"]
mod external;
#[path = "reliability/media_queue.rs"]
mod media_queue;
#[path = "reliability/nfo_mappings.rs"]
mod nfo_mappings;

struct Fixture {
    _temp: tempfile::TempDir,
    _lock: fs::File,
    app: App,
    library: Library,
    output: std::path::PathBuf,
    media: String,
}
#[tokio::test]
async fn settings_requests_reject_unknown_sources_without_saving_them() {
    let fixture = Fixture::empty().await;
    let (revision, current) = db::settings(&fixture.app.db).await.unwrap();
    let mut settings = current.clone();
    settings.sources.push("unknown-source".into());
    let response = api::router(fixture.app.clone(), fixture.app.data.join("ui"))
        .oneshot(
            axum::http::Request::builder()
                .method("PUT")
                .uri("/api/v1/settings")
                .header("host", "127.0.0.1")
                .header("authorization", "Bearer test-token")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(
                    json!({"revision":revision,"settings":settings}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::BAD_REQUEST);
    let (actual_revision, actual) = db::settings(&fixture.app.db).await.unwrap();
    assert_eq!(actual_revision, revision);
    assert_eq!(actual.sources, current.sources);
}

#[tokio::test]
async fn multipart_sidecars_reuse_one_poster_and_one_movie_record() {
    for (mode, optimize) in [("copy", false), ("copy", true), ("metadata_only", true)] {
        let mut f = Fixture::new(mode).await;
        let (_, mut settings) = db::settings(&f.app.db).await.unwrap();
        settings.naming = "{num}".into();
        settings.output.optimize_plex_multipart = optimize;
        settings.poster = true;
        settings.output.art_required = true;
        let store = |s: &Settings| {
            sqlx::query("UPDATE settings SET value=?").bind(serde_json::to_string(s).unwrap())
        };
        sqlx::query("UPDATE media SET metadata=? WHERE id=?")
            .bind(json!({"title":"A & B","cover":"https://example.invalid/cover.jpg"}).to_string())
            .bind(&f.media)
            .execute(&f.app.db)
            .await
            .unwrap();
        // Different bytes per call make a duplicate network/crop request observable.
        let script = f._temp.path().join("poster.py");
        fs::write(&script,r#"import hashlib,json,pathlib,sys
for line in sys.stdin:
    r=json.loads(line)
    p=r["params"]
    folder=pathlib.Path(p["staging_dir"])
    with (folder/"asset-calls").open("ab") as calls:
        calls.write(b"1")
    data=b"poster:"+p["name"].encode()
    (folder/p["name"]).write_bytes(data)
    print(json.dumps({"id":r["id"],"jsonrpc":"2.0","protocol_version":2,"result":{"sha256":hashlib.sha256(data).hexdigest()}}),flush=True)
"#).unwrap();
        f.app.worker = worker::Pool::new(
            std::env::var("OTTERTROVE_TEST_PYTHON").unwrap_or_else(|_| "python".into()),
            script,
        );
        for (nfo, poster) in [(false, false), (true, false), (false, true), (true, true)] {
            settings.output.multipart_nfo = nfo;
            settings.output.multipart_poster = poster;
            store(&settings).execute(&f.app.db).await.unwrap();
            let plan = organize::create(&f.app, &f.media).await.unwrap();
            assert!(plan.conflicts.is_empty(), "{:?}", plan.conflicts);
            let nfos = plan.operations.iter().filter(|o| o.kind == "nfo").count();
            assert_eq!(
                nfos,
                if !nfo {
                    1
                } else if mode == "copy" {
                    3
                } else {
                    2
                }
            );
            assert_eq!(
                plan.operations
                    .iter()
                    .filter(|o| o.kind == "poster_copy")
                    .count(),
                if poster { 2 } else { 0 }
            );
        }
        let (plan, job, cfg) = f.plan_job().await;
        organize::execute(&f.app, &job, &plan.id, &cfg)
            .await
            .unwrap();
        let poster = &plan
            .operations
            .iter()
            .find(|o| o.kind == "poster")
            .unwrap()
            .target;
        let dir = Path::new(poster).parent().unwrap();
        let xml = fs::read(
            &plan
                .operations
                .iter()
                .find(|o| o.kind == "nfo")
                .unwrap()
                .target,
        )
        .unwrap();
        let image = fs::read(poster).unwrap();
        for part in [1, 2] {
            let stem = if mode == "copy" && optimize {
                format!("ABC-123 - cd{part}")
            } else {
                format!("ABC-123-CD{part}")
            };
            assert_eq!(fs::read(dir.join(format!("{stem}.nfo"))).unwrap(), xml);
            assert_eq!(fs::read(dir.join(format!("{stem}.jpg"))).unwrap(), image);
            assert!(dir.join(format!("{stem}.mkv")).is_file());
        }
        if mode == "copy" && optimize {
            assert!(dir.join("movie.nfo").is_file() && dir.join("poster.jpg").is_file());
            let id = ottertrove_engine::library_index::queue(&f.app, &f.library.id, &id())
                .await
                .unwrap();
            let refresh: Job = sqlx::query_as("SELECT * FROM jobs WHERE id=?")
                .bind(id)
                .fetch_one(&f.app.db)
                .await
                .unwrap();
            ottertrove_engine::library_index::execute(&f.app, &refresh, &f.library.id, &cfg)
                .await
                .unwrap();
            let movies: Vec<(String, i64)> =
                sqlx::query_as("SELECT movie_key,json_array_length(files) FROM library_movies")
                    .fetch_all(&f.app.db)
                    .await
                    .unwrap();
            assert_eq!(movies, [("abc-123".into(), 2)]);
        }
        assert_eq!(
            fs::read(
                f.app
                    .data
                    .join("staging")
                    .join(&plan.id)
                    .join("asset-calls")
            )
            .unwrap(),
            b"1"
        );
        assert!(
            !organize::create(&f.app, &f.media)
                .await
                .unwrap()
                .conflicts
                .is_empty()
        );
        f.app.worker.close().await;
    }
}

#[tokio::test]
async fn video_sidecar_options_apply_to_a_single_video() {
    let f = Fixture::new("copy").await;
    sqlx::query("DELETE FROM files WHERE path LIKE '%CD2.mkv' OR kind='subtitle'")
        .execute(&f.app.db)
        .await
        .unwrap();
    sqlx::query("UPDATE media SET metadata=? WHERE id=?")
        .bind(
            json!({
                "title": "A & B",
                "actress": ["Example"],
                "cover": "https://example.invalid/cover.jpg"
            })
            .to_string(),
        )
        .bind(&f.media)
        .execute(&f.app.db)
        .await
        .unwrap();
    let (_, mut settings) = db::settings(&f.app.db).await.unwrap();
    settings.poster = true;
    settings.output.art_required = true;
    settings.output.multipart_nfo = true;
    settings.output.multipart_poster = true;
    sqlx::query("UPDATE settings SET value=?")
        .bind(serde_json::to_string(&settings).unwrap())
        .execute(&f.app.db)
        .await
        .unwrap();

    let plan = organize::create(&f.app, &f.media).await.unwrap();
    let video = plan
        .operations
        .iter()
        .find(|operation| operation.kind == "media")
        .unwrap();
    let video_path = Path::new(&video.target);
    assert_eq!(
        plan.operations
            .iter()
            .filter(|operation| operation.kind == "nfo")
            .count(),
        2
    );
    assert!(plan.operations.iter().any(|operation| {
        operation.kind == "nfo" && Path::new(&operation.target) == video_path.with_extension("nfo")
    }));
    assert_eq!(
        plan.operations
            .iter()
            .filter(|operation| operation.kind == "poster_copy")
            .count(),
        1
    );
    assert!(plan.operations.iter().any(|operation| {
        operation.kind == "poster_copy"
            && Path::new(&operation.target) == video_path.with_extension("jpg")
    }));
}

#[tokio::test]
async fn media_server_options_control_plan_files_and_nfo() {
    let f = Fixture::new("copy").await;
    let (_, mut settings) = db::settings(&f.app.db).await.unwrap();
    settings.extra_fanart = true;
    settings.output.nfo = "custom".into();
    settings.output.video = Some("{num}-saved".into());
    sqlx::query("UPDATE media SET metadata=?,origins=? WHERE id=?")
        .bind(
            json!({"title":"A & B","score":"8.6","preview_pics":["https://example.org/1.jpg"]})
                .to_string(),
        )
        .bind(json!({"score":"javdb"}).to_string())
        .bind(&f.media)
        .execute(&f.app.db)
        .await
        .unwrap();
    let store = |s: &Settings| {
        sqlx::query("UPDATE settings SET value=?").bind(serde_json::to_string(s).unwrap())
    };
    store(&settings).execute(&f.app.db).await.unwrap();
    let filename = |plan: &Plan, kind: &str| {
        Path::new(
            &plan
                .operations
                .iter()
                .find(|o| o.kind == kind)
                .unwrap()
                .target,
        )
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned()
    };
    let xml = |plan: &Plan| {
        plan.operations
            .iter()
            .find(|o| o.kind == "nfo")
            .unwrap()
            .content
            .clone()
            .unwrap()
    };
    let plan = organize::create(&f.app, &f.media).await.unwrap();
    assert_eq!(filename(&plan, "nfo"), "custom.nfo");
    assert_eq!(filename(&plan, "extra_fanart"), "extrafanart1.jpg");
    assert!(!plan.warnings.iter().any(|w| w.contains("Plex")));
    let old = xml(&plan);
    for expected in [
        "<rating>8.6</rating>",
        "<title>A &amp; B</title>",
        "<mpaa>NC-17</mpaa>",
        "<country>日本</country>",
    ] {
        assert!(old.contains(expected));
    }
    settings.output.structured_ratings = true;
    settings.output.identifier_in_title = true;
    settings.output.omit_default_country = true;
    settings.output.emby_extra_fanart = true;
    settings.output.video_named_nfo = true;
    settings.output.optimize_plex_multipart = true;
    store(&settings).execute(&f.app.db).await.unwrap();
    let plan = organize::create(&f.app, &f.media).await.unwrap();
    assert_eq!(filename(&plan, "nfo"), "custom.nfo");
    assert_eq!(filename(&plan, "extra_fanart"), "fanart1.jpg");
    assert!(plan.warnings.iter().any(|w| w.contains("Plex")));
    assert!(
        plan.operations
            .iter()
            .any(|op| op.target.ends_with("ABC-123-saved - cd1.mkv"))
    );
    let new = xml(&plan);
    for expected in [
        "<ratings><rating name=\"javdb\" max=\"10\" default=\"true\"><value>8.6</value>",
        "<title>ABC-123 A &amp; B</title>",
        "<mpaa>NC-17</mpaa>",
    ] {
        assert!(new.contains(expected));
    }
    assert!(!new.contains("<country>"));
    sqlx::query("DELETE FROM files WHERE media_id=? AND (path LIKE '%CD2.mkv' OR kind='subtitle')")
        .bind(&f.media)
        .execute(&f.app.db)
        .await
        .unwrap();
    settings.extra_fanart = false;
    settings.output.omit_default_country = false;
    settings.output.omit_default_certification = true;
    settings.output.nfo_title = Some("[{num}] {title}".into());
    sqlx::query("UPDATE media SET reviewed=? WHERE id=?")
        .bind(json!({"score":9}).to_string())
        .bind(&f.media)
        .execute(&f.app.db)
        .await
        .unwrap();
    store(&settings).execute(&f.app.db).await.unwrap();
    let (plan, job, cfg) = f.plan_job().await;
    assert_eq!(filename(&plan, "nfo"), "ABC-123-saved.nfo");
    assert!(!plan.warnings.iter().any(|w| w.contains("Plex")));
    let current = xml(&plan);
    assert!(
        current.contains("<title>[ABC-123] A &amp; B</title>")
            && current.contains("<country>日本</country>")
            && !current.contains("<mpaa>")
    );
    assert!(current.contains("name=\"ottertrove\"") && current.contains("<value>9</value>"));
    organize::execute(&f.app, &job, &plan.id, &cfg)
        .await
        .unwrap();
    assert_eq!(
        fs::read_to_string(
            &plan
                .operations
                .iter()
                .find(|o| o.kind == "nfo")
                .unwrap()
                .target
        )
        .unwrap(),
        current
    );
    settings.extra_fanart = true;
    settings.mode = "metadata_only".into();
    store(&settings).execute(&f.app.db).await.unwrap();
    let plan = organize::create(&f.app, &f.media).await.unwrap();
    assert_eq!(filename(&plan, "nfo"), "ABC-123-CD1.nfo");
    assert_eq!(filename(&plan, "extra_fanart"), "extrafanart1.jpg");
    settings.nfo = false;
    store(&settings).execute(&f.app.db).await.unwrap();
    assert!(
        !organize::create(&f.app, &f.media)
            .await
            .unwrap()
            .operations
            .iter()
            .any(|o| o.kind == "nfo")
    );
}

#[tokio::test]
async fn suffix_settings_control_actual_files_and_nfo_independently() {
    for keep in [false, true] {
        for write in [false, true] {
            let mut f = Fixture::empty().await;
            // Keep the published input within its working directory for the second plan.
            f.output = Path::new(&f.library.root).join("organized");
            fs::create_dir(&f.output).unwrap();
            sqlx::query("UPDATE media_libraries SET path=? WHERE id=?")
                .bind(f.output.to_string_lossy().as_ref())
                .bind(&f.library.id)
                .execute(&f.app.db)
                .await
                .unwrap();
            let (_, mut settings) = db::settings(&f.app.db).await.unwrap();
            settings.mode = "move".into();
            settings.naming = "{num}".into();
            settings.suffix.keep = keep;
            settings.suffix.write_nfo = write;
            settings.output.custom_tags = vec!["全局".into()];
            let uc = settings
                .suffix
                .rules
                .iter_mut()
                .find(|r| r.standard == "-UC")
                .unwrap();
            uc.genres = vec!["类别甲".into(), "类别乙".into()];
            uc.tags = vec!["全局".into(), "字幕".into(), "A & B".into()];
            sqlx::query("UPDATE settings SET value=?")
                .bind(serde_json::to_string(&settings).unwrap())
                .execute(&f.app.db)
                .await
                .unwrap();
            let root = Path::new(&f.library.root);
            fs::write(root.join("ABC-123_uc.mp4"), "video").unwrap();
            fs::write(root.join("ABC-123_uc.zh-CN.forced.srt"), "subtitle").unwrap();
            f.scan().await.unwrap();
            f.media = sqlx::query_scalar(
                "SELECT id FROM media WHERE identifier='ABC-123' AND grouping_state='ready'",
            )
            .fetch_one(&f.app.db)
            .await
            .unwrap();
            sqlx::query("UPDATE media SET metadata=? WHERE id=?")
                .bind(json!({"title":"title","genre":["来源"]}).to_string())
                .bind(&f.media)
                .execute(&f.app.db)
                .await
                .unwrap();
            let (plan, job, cfg) = f.plan_job().await;
            let base = if keep { "ABC-123-UC" } else { "ABC-123" };
            for tail in [".mp4", ".zh-CN.forced.srt"] {
                assert!(plan.operations.iter().any(|o| {
                    Path::new(&o.target).file_name().unwrap().to_string_lossy()
                        == format!("{base}{tail}")
                }));
            }
            let nfo = plan.operations.iter().find(|o| o.kind == "nfo").unwrap();
            let xml = nfo.content.as_deref().unwrap();
            assert!(xml.contains("<genre>来源</genre>"));
            assert_eq!(xml.matches("<tag>全局</tag>").count(), 1);
            for item in [
                "<genre>类别甲</genre>",
                "<genre>类别乙</genre>",
                "<tag>字幕</tag>",
                "<tag>A &amp; B</tag>",
            ] {
                assert_eq!(xml.contains(item), write);
            }
            organize::execute(&f.app, &job, &plan.id, &cfg)
                .await
                .unwrap();
            for op in &plan.operations {
                assert!(Path::new(&op.target).is_file());
            }
            assert_eq!(fs::read_to_string(&nfo.target).unwrap(), xml);
            let saved = db::files(&f.app.db, &f.media)
                .await
                .unwrap()
                .into_iter()
                .find(|f| f.kind == "video")
                .unwrap();
            assert_eq!(saved.raw_suffix.as_deref(), Some("_uc"));
            assert_eq!(saved.source_stem.as_deref(), Some("ABC-123_uc"));
            let mut next_cfg = db::settings(&f.app.db).await.unwrap().1;
            next_cfg.mode = "metadata_only".into();
            next_cfg.suffix.write_nfo = true;
            sqlx::query("UPDATE settings SET value=?")
                .bind(serde_json::to_string(&next_cfg).unwrap())
                .execute(&f.app.db)
                .await
                .unwrap();
            let next = organize::create(&f.app, &f.media).await.unwrap();
            assert!(next.operations.iter().all(|o| o.source.is_none()));
            assert!(
                next.operations
                    .iter()
                    .find(|o| o.kind == "nfo")
                    .unwrap()
                    .content
                    .as_ref()
                    .unwrap()
                    .contains("<genre>类别乙</genre>")
            );
        }
    }
}
#[tokio::test]
async fn differently_marked_subtitle_needs_review() {
    let f = Fixture::empty().await;
    for name in ["ABC-123-C.mp4", "ABC-123-U.zh-CN.srt"] {
        fs::write(Path::new(&f.library.root).join(name), "v").unwrap();
    }
    assert!(
        f.scan().await.unwrap()["warnings"]
            .to_string()
            .contains("不同后缀版本")
    );
}
#[tokio::test]
async fn differently_marked_discs_need_review() {
    let f = Fixture::empty().await;
    for name in ["ABC-123-C-CD1.mp4", "ABC-123-U-CD2.mp4"] {
        fs::write(Path::new(&f.library.root).join(name), "v").unwrap();
    }
    let result = f.scan().await.unwrap();
    assert!(result["warnings"].to_string().contains("不同后缀版本"));
    let state: String = sqlx::query_scalar("SELECT grouping_state FROM media")
        .fetch_one(&f.app.db)
        .await
        .unwrap();
    assert_eq!(state, "needs_review");
}

#[tokio::test]
async fn media_library_refresh_reads_adult_certifications_for_list_and_detail() {
    use axum::{
        body::{Body, to_bytes},
        http::{Request, StatusCode},
    };
    use ottertrove_engine::library_index;

    let f = Fixture::empty().await;
    let samples = [
        (
            "adult",
            Some("<movie><mpaa> US: nc-17 </mpaa></movie>"),
            true,
        ),
        (
            "adult-multiple",
            Some("<movie><mpaa>PG-13</mpaa><mpaa>AU:R18+</mpaa></movie>"),
            true,
        ),
        (
            "adult-local",
            Some("<movie><mpaa>限制級</mpaa></movie>"),
            true,
        ),
        ("guidance", Some("<movie><mpaa>PG-13</mpaa></movie>"), false),
        (
            "unknown",
            Some("<movie><mpaa>R18-other</mpaa></movie>"),
            false,
        ),
        ("unrated", Some("<movie><mpaa> </mpaa></movie>"), false),
        ("score", Some("<movie><rating>9.2</rating></movie>"), false),
        ("invalid", Some("<movie><mpaa>NC-17</mpaa>"), false),
        ("missing", None, false),
    ];
    for (title, nfo, _) in samples {
        let directory = Path::new(&f.output).join(title);
        fs::create_dir(&directory).unwrap();
        fs::write(directory.join("sample.mkv"), b"test video").unwrap();
        if let Some(nfo) = nfo {
            fs::write(directory.join("movie.nfo"), nfo).unwrap();
        }
    }
    let refresh = || async {
        let job_id = library_index::queue(&f.app, &f.library.id, &id())
            .await
            .unwrap();
        let job: Job = sqlx::query_as("SELECT * FROM jobs WHERE id=?")
            .bind(job_id)
            .fetch_one(&f.app.db)
            .await
            .unwrap();
        let settings = db::settings(&f.app.db).await.unwrap().1;
        library_index::execute(&f.app, &job, &f.library.id, &settings)
            .await
            .unwrap();
    };
    let router = api::router(f.app.clone(), f._temp.path().into());
    let get = |path: String| {
        let router = router.clone();
        async move {
            let response = router
                .oneshot(
                    Request::builder()
                        .uri(path)
                        .header("host", "127.0.0.1")
                        .header("authorization", "Bearer test-token")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()
        }
    };

    for nfo_added in [false, true] {
        if nfo_added {
            fs::write(
                f.output.join("missing/movie.nfo"),
                "<movie><mpaa>NC-17</mpaa></movie>",
            )
            .unwrap();
        }
        refresh().await;
        let page = get("/api/v1/library-movies".into()).await;
        assert_eq!(page["total"], samples.len());
        for (title, _, restricted) in samples {
            let expected = json!(restricted || (nfo_added && title == "missing"));
            let movie = page["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["title"] == title)
                .unwrap();
            assert_eq!(movie.get("age_restricted"), Some(&expected), "{title}");
            let detail = get(format!(
                "/api/v1/library-movies/{}",
                movie["id"].as_str().unwrap()
            ))
            .await;
            assert_eq!(detail.get("age_restricted"), Some(&expected), "{title}");
        }
    }
}

#[tokio::test]
async fn library_expression_filters_indexed_nfo_before_pagination_and_freezes_selection() {
    use axum::{
        body::{Body, to_bytes},
        http::{Request, StatusCode},
    };
    use ottertrove_engine::library_index;

    let f = Fixture::empty().await;
    let samples = [
        (
            "A",
            "<year>2017</year><actor><name>AAA</name></actor><genre>AAA</genre><genre>BBB</genre><ratings><rating default='true'><value>08.5</value></rating></ratings><runtime>095</runtime><plot>示例&quot;片段</plot><studio>样本 片商</studio>",
        ),
        (
            "B",
            "<premiered>2017-02-08</premiered><actor><name>BBB</name></actor><genre>BBB</genre><genre>AAA</genre><rating>7.8</rating><runtime>120</runtime>",
        ),
        (
            "C",
            "<premiered>2018-01-01</premiered><actor><name>CCC</name></actor><tag>测试</tag>",
        ),
        (
            "D",
            "<premiered>2017-03</premiered><actor><name>AAAB</name></actor><genre>AAA</genre><genre>BBB</genre>",
        ),
        (
            "E",
            "<year>2017</year><actor><name>AAA</name></actor><genre>AAA</genre><rating>无</rating>",
        ),
        ("F", "<actor><name> </name></actor><rating>未知</rating>"),
        ("Other", "<year>2020</year><actor><name>CCC</name></actor>"),
    ];
    for (name, tags) in samples {
        let directory = Path::new(&f.output).join(name);
        fs::create_dir(&directory).unwrap();
        fs::write(directory.join("sample.mkv"), b"test video").unwrap();
        let title = if name == "Other" {
            name.into()
        } else {
            format!("样片 {name}")
        };
        fs::write(
            directory.join("movie.nfo"),
            format!("<movie><title>{title}</title>{tags}</movie>"),
        )
        .unwrap();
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

    let router = api::router(f.app.clone(), f._temp.path().into());
    let get = |url: reqwest::Url| {
        let router = router.clone();
        async move {
            let response = router
                .oneshot(
                    Request::builder()
                        .uri(format!("{}?{}", url.path(), url.query().unwrap()))
                        .header("host", "127.0.0.1")
                        .header("authorization", "Bearer test-token")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let status = response.status();
            let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
            (
                status,
                serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
            )
        }
    };
    let page = |expression: &str, q: &str, library_id: &str, offset: usize, limit: usize| {
        let mut url = reqwest::Url::parse("http://127.0.0.1/api/v1/library-movies").unwrap();
        url.query_pairs_mut()
            .append_pair("library_id", library_id)
            .append_pair("q", q)
            .append_pair("filter_expr", expression)
            .append_pair("offset", &offset.to_string())
            .append_pair("limit", &limit.to_string());
        get(url)
    };
    let suggestions = |field: &str, q: &str, library_id: &str| {
        let mut url = reqwest::Url::parse("http://127.0.0.1/api/v1/library-filter-values").unwrap();
        url.query_pairs_mut()
            .append_pair("library_id", library_id)
            .append_pair("field", field)
            .append_pair("q", q);
        get(url)
    };
    for (field, q, scope, expected) in [
        (
            "演员",
            "",
            f.library.id.as_str(),
            json!(["AAA", "CCC", "AAAB", "BBB"]),
        ),
        ("ACTOR", "aa", "", json!(["AAA", "AAAB"])),
        (
            "studio",
            " 本 片 ",
            f.library.id.as_str(),
            json!(["样本 片商"]),
        ),
        ("actor", "aaa", "other-library", json!([])),
    ] {
        let result = suggestions(field, q, scope).await;
        assert_eq!(result, (StatusCode::OK, expected), "{field}: {q}");
    }
    assert_eq!(suggestions("年份", "", "").await.0, StatusCode::BAD_REQUEST);
    let expression = "年份:2017 且 (演员:AAA 或 演员:BBB) 且 (类型:AAA 且 类型:BBB) 或 演员:CCC";
    let mut ids = Vec::new();
    for (offset, title) in ["样片 A", "样片 B", "样片 C"].into_iter().enumerate() {
        let (status, result) = page(expression, "样片", &f.library.id, offset, 1).await;
        assert_eq!(status, StatusCode::OK, "{result}");
        assert_eq!(result["total"], 3);
        assert_eq!(result["items"][0]["title"], title);
        ids.push(result["items"][0]["id"].as_str().unwrap().to_owned());
    }
    assert_eq!(page(expression, "", "", 0, 10).await.1["total"], 4);
    assert_eq!(
        page(expression, "", "other-library", 0, 10).await.1["total"],
        0
    );

    for (filter, expected) in [
        (
            "year：2017 AND （actor:aaa OR actor:bbb OR actor:CCC） AND genre=AAA AND 类别:BBB",
            2,
        ),
        ("年份:2017 且 演员~AAA", 3),
        ("演员:? 且 NOT 演员:AAA", 3),
        ("非 演员:AAA", 4),
        ("rating>=8.5 且 runtime<=95", 1),
        ("评分:0", 0),
        ("发行日期>=2017-02-08 且 premiered<2018-01-01", 1),
        ("发行日期:2017", 4),
        ("发行日期:2017-02", 1),
        ("发行日期:2017-03", 1),
        ("发行日期:2017-02-08", 1),
        ("发行日期<2017-03", 1),
        ("发行日期>=2017-03", 2),
        ("发行日期:?", 5),
        ("片商:\"样本 片商\" 且 简介~\"示例\\\"片段\"", 1),
        ("title:\"空值 ' 样本\"", 0),
    ] {
        let (status, result) = page(filter, "样片", &f.library.id, 0, 10).await;
        assert_eq!(status, StatusCode::OK, "{filter}: {result}");
        assert_eq!(result["total"], expected, "{filter}: {result}");
    }
    let nested = format!("{}演员:AAA", "非 (".repeat(8)) + &")".repeat(8);
    let (status, result) = page(&nested, "样片", &f.library.id, 0, 10).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["total"], 2);
    let conditions = vec!["简介:?"; 64].join(" 或 ");
    assert_eq!(
        page(&conditions, "", &f.library.id, 0, 10).await.1["total"],
        1
    );
    let (status, invalid) = page("年份:2017 且 未知:AAA", "", &f.library.id, 0, 10).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        invalid["error"]["message"]
            .as_str()
            .unwrap()
            .contains("第 11 个字符")
    );
    for filter in [
        "演员>AAA".into(),
        "（演员:AAA".into(),
        "发行日期:2023-02-29".into(),
        "发行日期:2023-13".into(),
        "评分:abc".into(),
        format!("{conditions} 或 简介:?"),
        format!("{}年份:2017{}", "(".repeat(17), ")".repeat(17)),
        format!("简介:{}", "字".repeat(510)),
    ] {
        assert_eq!(
            page(&filter, "", &f.library.id, 0, 10).await.0,
            StatusCode::BAD_REQUEST,
            "{filter}"
        );
    }

    let request = |count, excluded_movie_ids| JobRequest::RescrapeLibrary {
        selection: MovieSelection::Filter {
            library_id: Some(f.library.id.clone()),
            q: "样片".into(),
            filter_expr: Some(expression.into()),
            count,
            excluded_movie_ids,
        },
        mode: RescrapeMode::Nfo,
    };
    for invalid in [request(4, vec![]), request(3, vec!["out-of-scope".into()])] {
        assert!(scheduler::submit(&f.app, invalid, &id()).await.is_err());
    }
    let (job_id, _) = scheduler::submit(&f.app, request(3, vec![ids.remove(0)]), &id())
        .await
        .unwrap();
    let job: Job = sqlx::query_as("SELECT * FROM jobs WHERE id=?")
        .bind(job_id)
        .fetch_one(&f.app.db)
        .await
        .unwrap();
    ids.sort_unstable();
    assert_eq!(
        job.payload["selection"],
        json!({"type": "movies", "movie_ids": ids})
    );
}

async fn finished(app: &App, job_id: &str) -> Job {
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        loop {
            let job: Job = sqlx::query_as("SELECT * FROM jobs WHERE id=?")
                .bind(job_id)
                .fetch_one(&app.db)
                .await
                .unwrap();
            if !matches!(job.status.as_str(), "queued" | "running") {
                return job;
            }
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn queue_exposes_live_scrape_counts_only_while_running() {
    use ottertrove_engine::catalog::{self, CatalogQuery};
    let f = Fixture::new("copy").await;
    let lock = f.app.executions.lock(&f.media).await;
    let (job, _) = scheduler::submit(
        &f.app,
        JobRequest::Scrape {
            media_ids: vec![f.media.clone()],
        },
        &id(),
    )
    .await
    .unwrap();
    let runner = tokio::spawn(scheduler::run(f.app.clone()));
    let query = CatalogQuery {
        view: "queue".into(),
        limit: 50,
        ..Default::default()
    };
    let snapshot = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let value = catalog::summary(&f.app, &query).await.unwrap();
            if value["active"][&job]["phase"] == "scrape" {
                break value;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(snapshot["job_counts"]["running"], 1);
    assert_eq!(snapshot["active"][&job]["completed"], 0);
    assert_eq!(snapshot["active"][&job]["total"], 1);
    assert!(
        catalog::summary(
            &f.app,
            &CatalogQuery {
                library_id: f.library.id.clone(),
                view: "queue".into(),
                limit: 50,
                ..Default::default()
            }
        )
        .await
        .unwrap()["active"]
            .is_null()
    );
    sqlx::query("UPDATE jobs SET cancel_requested=1 WHERE id=?")
        .bind(&job)
        .execute(&f.app.db)
        .await
        .unwrap();
    drop(lock);
    finished(&f.app, &job).await;
    f.app.stop.cancel();
    runner.await.unwrap().unwrap();
    assert!(catalog::summary(&f.app, &query).await.unwrap()["active"].is_null());
}

#[tokio::test]
async fn restoring_an_organized_movie_uses_its_latest_rescraped_nfo() {
    let mut f = Fixture::new("copy").await;
    let mut settings = db::settings(&f.app.db).await.unwrap().1;
    settings.sources = vec!["avwiki".into()];
    settings.naming = "{num}".into();
    sqlx::query("UPDATE settings SET value=?")
        .bind(serde_json::to_string(&settings).unwrap())
        .execute(&f.app.db)
        .await
        .unwrap();
    let script = f._temp.path().join("metadata.py");
    fs::write(&script, r#"import json, sys
for line in sys.stdin:
    req = json.loads(line)
    assert req["method"] == "scrape"
    data = {"title": "Source title", "plot": "New plot"}
    print(json.dumps({"id": req["id"], "jsonrpc": "2.0", "protocol_version": 2, "result": {"status": "ok", "data": data}}), flush=True)
"#).unwrap();
    f.app.worker = worker::Pool::new(
        std::env::var("OTTERTROVE_TEST_PYTHON").unwrap_or_else(|_| "python".into()),
        script,
    );
    let (plan, job, _) = f.plan_job().await;
    let runner = tokio::spawn(scheduler::run(f.app.clone()));
    assert_eq!(finished(&f.app, &job.id).await.status, "succeeded");
    let movie: String = sqlx::query_scalar("SELECT id FROM library_movies")
        .fetch_one(&f.app.db)
        .await
        .unwrap();
    let request = JobRequest::RescrapeLibrary {
        mode: RescrapeMode::Nfo,
        selection: MovieSelection::Movies {
            movie_ids: vec![movie],
        },
    };
    let (task, _) = scheduler::submit(&f.app, request, &id()).await.unwrap();
    let result = finished(&f.app, &task).await;
    assert_eq!(result.status, "succeeded", "{:?}", result.result);
    f.app.stop.cancel();
    runner.await.unwrap().unwrap();
    let nfo = &plan
        .operations
        .iter()
        .find(|op| op.kind == "nfo")
        .unwrap()
        .target;
    assert!(fs::read_to_string(nfo).unwrap().contains("New plot"));
    assert_eq!(db::reconcile_restored(&f.app.db).await.unwrap(), 0);
    fs::write(nfo, b"external changes").unwrap();
    assert_eq!(db::reconcile_restored(&f.app.db).await.unwrap(), 1);
}

#[tokio::test]
async fn library_rescrape_freezes_the_filter_and_retries_only_failed_files() {
    use axum::{body::Body, http::Request};
    let mut f = Fixture::empty().await;
    let dir = Path::new(&f.output);
    for disc in ["CD1", "CD2"] {
        fs::write(dir.join(format!("ABC-123-{disc}.mkv")), b"video").unwrap();
        fs::write(dir.join(format!("ABC-123-{disc}.nfo")),
            format!(r#"<movie><title>{disc}</title><plot/><tag>local</tag><resume><position>45</position></resume><custom id="keep"/></movie>"#)).unwrap();
        fs::write(dir.join(format!("ABC-123-{disc}.jpg")), b"original").unwrap();
    }
    for file in [
        "ABC-123.srt",
        "DEF-456.mp4",
        "DEF-456.nfo",
        "poster.jpg",
        "movie.nfo",
    ] {
        fs::write(dir.join(file), b"other").unwrap();
    }
    let script = f._temp.path().join("rescrape.py");
    fs::write(&script, r#"import hashlib,json,pathlib,sys
root=pathlib.Path(__file__).parent
for line in sys.stdin:
    req=json.loads(line)
    p=req["params"]
    reply={"jsonrpc":"2.0","protocol_version":2,"id":req["id"]}
    if req["method"]=="scrape":
        reply["result"]={"status":"ok","data":{"title":"Source title","plot":"Fresh & new","cover":"https://example.test/cover.jpg","genre":["one","two"]}}
    elif not (root/"allow").exists():
        reply["error"]={"message":"offline"}
    else:
        with (root/"downloads").open("ab") as out:
            out.write(b"1")
        data=b"\xff\xd8\xffimage"
        (pathlib.Path(p["staging_dir"])/p["name"]).write_bytes(data)
        reply["result"]={"sha256":hashlib.sha256(data).hexdigest()}
    print(json.dumps(reply),flush=True)
"#).unwrap();
    f.app.worker = worker::Pool::new(
        std::env::var("OTTERTROVE_TEST_PYTHON").unwrap_or_else(|_| "python".into()),
        script,
    );
    let mut settings = db::settings(&f.app.db).await.unwrap().1;
    settings.sources = vec!["avwiki".into()];
    settings.source_options.clear();
    sqlx::query("UPDATE settings SET value=?")
        .bind(serde_json::to_string(&settings).unwrap())
        .execute(&f.app.db)
        .await
        .unwrap();
    let index = ottertrove_engine::library_index::queue(&f.app, &f.library.id, &id())
        .await
        .unwrap();
    let runner = tokio::spawn(scheduler::run(f.app.clone()));
    assert_eq!(finished(&f.app, &index).await.status, "succeeded");
    let movie: String =
        sqlx::query_scalar("SELECT id FROM library_movies WHERE movie_key='abc-123'")
            .fetch_one(&f.app.db)
            .await
            .unwrap();
    let request = JobRequest::RescrapeLibrary {
        selection: MovieSelection::Filter {
            library_id: Some(f.library.id.clone()),
            q: "ABC".into(),
            filter_expr: None,
            count: 1,
            excluded_movie_ids: Vec::new(),
        },
        mode: RescrapeMode::Both,
    };
    let key = id();
    let (job_id, _) = scheduler::submit(&f.app, request.clone(), &key)
        .await
        .unwrap();
    let job = finished(&f.app, &job_id).await;
    assert_eq!(
        job.status, "partially_completed",
        "{:?} {:?}",
        job.error, job.result
    );
    assert_eq!(job.payload["selection"]["movie_ids"], json!([movie]));
    assert_eq!(job.result.unwrap()["succeeded"], 2);
    for disc in ["CD1", "CD2"] {
        let nfo = fs::read_to_string(dir.join(format!("ABC-123-{disc}.nfo"))).unwrap();
        for field in [
            &format!("<title>{disc}</title>"),
            "<plot>Fresh &amp; new</plot>",
            "<tag>local</tag>",
            "<position>45</position>",
            r#"<custom id="keep"/>"#,
            "<genre>two</genre>",
        ] {
            assert!(nfo.contains(field), "{nfo}");
        }
        assert_eq!(
            fs::read(dir.join(format!("ABC-123-{disc}.jpg"))).unwrap(),
            b"original"
        );
    }
    let nfo = dir.join("ABC-123-CD1.nfo");
    fs::write(&nfo, "<movie><title>Edited after job</title></movie>").unwrap();
    fs::write(f._temp.path().join("allow"), b"ok").unwrap();
    let router = api::router(f.app.clone(), f._temp.path().into());
    let response = router
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/jobs/{job_id}/retry"))
                .header("host", "127.0.0.1")
                .header("authorization", "Bearer test-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::ACCEPTED);
    assert_eq!(finished(&f.app, &job_id).await.status, "succeeded");
    assert_eq!(
        fs::read_to_string(&nfo).unwrap(),
        "<movie><title>Edited after job</title></movie>"
    );
    assert_eq!(fs::read(f._temp.path().join("downloads")).unwrap(), b"1");
    for disc in ["CD1", "CD2"] {
        assert_eq!(
            fs::read(dir.join(format!("ABC-123-{disc}.jpg"))).unwrap(),
            b"\xff\xd8\xffimage"
        );
        assert_eq!(
            fs::read(dir.join(format!("ABC-123-{disc}.mkv"))).unwrap(),
            b"video"
        );
    }
    for file in [
        "ABC-123.srt",
        "DEF-456.mp4",
        "DEF-456.nfo",
        "poster.jpg",
        "movie.nfo",
    ] {
        assert_eq!(fs::read(dir.join(file)).unwrap(), b"other");
    }
    assert_eq!(
        scheduler::submit(&f.app, request, &key).await.unwrap(),
        (job_id, false)
    );
    let single = |mode| JobRequest::RescrapeLibrary {
        selection: MovieSelection::Movies {
            movie_ids: vec![movie.clone()],
        },
        mode,
    };
    let (job_id, _) = scheduler::submit(&f.app, single(RescrapeMode::Nfo), &id())
        .await
        .unwrap();
    assert_eq!(finished(&f.app, &job_id).await.status, "succeeded");
    assert!(
        fs::read_to_string(&nfo)
            .unwrap()
            .contains("Fresh &amp; new")
    );
    assert_eq!(fs::read(f._temp.path().join("downloads")).unwrap(), b"1");
    fs::write(&nfo, b"<movie>broken").unwrap();
    let (job_id, _) = scheduler::submit(&f.app, single(RescrapeMode::Poster), &id())
        .await
        .unwrap();
    assert_eq!(finished(&f.app, &job_id).await.status, "succeeded");
    assert_eq!(fs::read(&nfo).unwrap(), b"<movie>broken");
    assert_eq!(fs::read(f._temp.path().join("downloads")).unwrap(), b"11");
    let (job_id, _) = scheduler::submit(&f.app, single(RescrapeMode::Nfo), &id())
        .await
        .unwrap();
    assert_eq!(
        finished(&f.app, &job_id).await.status,
        "partially_completed"
    );
    assert_eq!(fs::read(&nfo).unwrap(), b"<movie>broken");
    f.app.stop.cancel();
    runner.await.unwrap().unwrap();
}

impl Fixture {
    async fn empty() -> Self {
        let f = Self::new("copy").await;
        sqlx::query("DELETE FROM files")
            .execute(&f.app.db)
            .await
            .unwrap();
        sqlx::query("DELETE FROM media")
            .execute(&f.app.db)
            .await
            .unwrap();
        for file in fs::read_dir(&f.library.root).unwrap() {
            fs::remove_file(file.unwrap().path()).unwrap();
        }
        f
    }
    async fn scan(&self) -> anyhow::Result<serde_json::Value> {
        let (job_id, _) = scheduler::submit(
            &self.app,
            JobRequest::Scan {
                library_id: self.library.id.clone(),
            },
            &id(),
        )
        .await?;
        let job: Job = sqlx::query_as("SELECT * FROM jobs WHERE id=?")
            .bind(job_id)
            .fetch_one(&self.app.db)
            .await?;
        ottertrove_engine::scan::execute(
            &self.app,
            &job,
            &self.library.id,
            &db::settings(&self.app.db).await?.1,
        )
        .await
    }
    async fn new(mode: &str) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        let (pool, lock) = db::open(&data).await.unwrap();
        let root = temp.path().join("inbox");
        let output = temp.path().join("library");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&output).unwrap();
        let library = Library {
            id: id(),
            name: "Test".into(),
            root: fs::canonicalize(&root).unwrap().to_string_lossy().into(),
        };
        sqlx::query("INSERT INTO libraries(id,name,root) VALUES(?,?,?)")
            .bind(&library.id)
            .bind(&library.name)
            .bind(&library.root)
            .execute(&pool)
            .await
            .unwrap();
        let output = fs::canonicalize(output).unwrap();
        sqlx::query("INSERT INTO media_libraries(id,name,path,is_default) VALUES(?,?,?,1)")
            .bind(&library.id)
            .bind(&library.name)
            .bind(output.to_string_lossy().as_ref())
            .execute(&pool)
            .await
            .unwrap();
        let media = id();
        sqlx::query("INSERT INTO media(id,library_id,identifier,group_key,metadata) VALUES(?,?,'ABC-123',?,?)").bind(&media).bind(&library.id).bind(id()).bind(json!({"title":"A & B <test>","actress":["Example"],"genre":["Test"],"score":12}).to_string()).execute(&pool).await.unwrap();
        for (name, kind) in [
            ("ABC-123-CD1.mkv", "video"),
            ("ABC-123-CD2.mkv", "video"),
            ("ABC-123.zh.srt", "subtitle"),
        ] {
            let path = Path::new(&library.root).join(name);
            fs::write(&path, format!("data for {name}")).unwrap();
            sqlx::query(
                "INSERT INTO files(id,media_id,path,size,modified,kind) VALUES(?,?,?,?,?,?)",
            )
            .bind(id())
            .bind(&media)
            .bind(path.to_string_lossy().as_ref())
            .bind(fs::metadata(&path).unwrap().len() as i64)
            .bind(organize::modified(&path).unwrap())
            .bind(kind)
            .execute(&pool)
            .await
            .unwrap();
        }
        let (_, mut settings) = db::settings(&pool).await.unwrap();
        settings.poster = false;
        settings.fanart = false;
        settings.mode = mode.into();
        settings.minimum_size = 0;
        sqlx::query("UPDATE settings SET value=?")
            .bind(serde_json::to_string(&settings).unwrap())
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO admin(id,password_hash,allow_local) VALUES(1,'fixture',0)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO sessions(token_hash,expires_at) VALUES(?,unixepoch()+3600)")
            .bind(ottertrove_engine::auth::hash("test-token"))
            .execute(&pool)
            .await
            .unwrap();
        let app = App {
            external: Default::default(),
            db: pool,
            data: fs::canonicalize(data).unwrap(),
            worker: worker::Pool::new("python".into(), "unused.py".into()),
            wake: Arc::new(Notify::new()),
            writes: Arc::new(Mutex::new(())),
            executions: Arc::default(),
            stop: CancellationToken::new(),
            desktop_token: Some("test-token".into()),
            bootstrap_token: "setup-test-token".into(),
            allowed_origin: None,
            logins: Default::default(),
            progress: Default::default(),
            auth_attempts: Arc::new(Mutex::new(Vec::new())),
        };
        Self {
            _temp: temp,
            _lock: lock,
            app,
            library,
            output,
            media,
        }
    }
    async fn plan_job(&self) -> (Plan, Job, Settings) {
        let plan = organize::create(&self.app, &self.media).await.unwrap();
        self.submit_plan(plan).await
    }
    async fn submit_plan(&self, plan: Plan) -> (Plan, Job, Settings) {
        assert!(plan.conflicts.is_empty());
        organize::validate(&self.app, &plan, true).await.unwrap();
        let plan = organize::confirm(&self.app, &plan.id).await.unwrap();
        let (job_id, _) = scheduler::submit(
            &self.app,
            JobRequest::Organize {
                plan_id: plan.id.clone(),
            },
            &id(),
        )
        .await
        .unwrap();
        let job = sqlx::query_as("SELECT * FROM jobs WHERE id=?")
            .bind(job_id)
            .fetch_one(&self.app.db)
            .await
            .unwrap();
        (plan, job, db::settings(&self.app.db).await.unwrap().1)
    }
}

#[tokio::test]
async fn job_names_resolve_existing_records_without_changing_execution_payloads() {
    use axum::{
        body::{Body, to_bytes},
        http::Request,
    };
    let f = Fixture::new("copy").await;
    let other = id();
    sqlx::query("INSERT INTO media(id,library_id,identifier,group_key) VALUES(?,?,'',?)")
        .bind(&other)
        .bind(&f.library.id)
        .bind(id())
        .execute(&f.app.db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO files(id,media_id,path,size,modified,kind) VALUES(?,?,?,1,'','video')",
    )
    .bind(id())
    .bind(&other)
    .bind(r"C:\inbox\待确认.mkv")
    .execute(&f.app.db)
    .await
    .unwrap();
    let movie = id();
    sqlx::query("INSERT INTO library_movies(id,library_id,directory,movie_key,title,original_title,identifier,metadata,files) VALUES(?,?,'dir','key','影片标题','','','{}','[]')")
        .bind(&movie).bind(&f.library.id).execute(&f.app.db).await.unwrap();
    let missing = id();
    let scrape = json!({"media_ids":[f.media,missing,other]});
    for (kind, payload) in [
        ("scan", json!({"library_id":f.library.id})),
        ("index_library", json!({"media_library_id":f.library.id})),
        ("scrape", scrape.clone()),
        (
            "rescrape_library",
            json!({"selection":{"movie_ids":[movie]}}),
        ),
        ("reset_organize", json!({"plan_id":missing})),
    ] {
        sqlx::query("INSERT INTO jobs(id,kind,status,payload,config,config_revision,idempotency_key,request_hash) VALUES(?,?,'failed',?,'{}',1,?,'hash')")
            .bind(kind).bind(kind).bind(payload.to_string()).bind(kind).execute(&f.app.db).await.unwrap();
    }
    let router = api::router(f.app.clone(), f._temp.path().into());
    let get = |path: &'static str| {
        let router = router.clone();
        async move {
            let response = router
                .oneshot(
                    Request::builder()
                        .uri(path)
                        .header("host", "127.0.0.1")
                        .header("authorization", "Bearer test-token")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()
        }
    };
    let page = get("/api/v1/jobs").await;
    let names = |kind: &str| {
        &page["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|j| j["kind"] == kind)
            .unwrap()["target_names"]
    };
    assert_eq!(names("scan")[&f.library.id], "Test");
    assert_eq!(names("index_library")[&f.library.id], "Test");
    assert_eq!(names("rescrape_library")[&movie], "影片标题");
    assert!(names("reset_organize").is_null());
    assert_eq!(names("scrape")[&f.media], "ABC-123-CD1.mkv");
    assert!(names("scrape")[&other].is_null());
    let detail = get("/api/v1/jobs/scrape").await;
    assert_eq!(detail["job"]["payload"], scrape);
    assert_eq!(detail["job"]["target_names"][&other], "待确认.mkv");
    assert!(detail["job"]["target_names"][&missing].is_null());
}

#[tokio::test]
async fn previews_defer_digests_until_background_organization() {
    use ottertrove_engine::catalog;

    for mode in ["move", "copy", "metadata_only"] {
        let f = Fixture::new(mode).await;
        let draft = organize::preview(&f.app, &f.media).await.unwrap();
        assert_eq!(draft.format_version, 4);
        assert!(draft.inputs.iter().all(|input| input.digest.is_none()));
        assert!(
            draft
                .operations
                .iter()
                .filter(|op| op.source.is_some())
                .all(|op| op.digest.is_none())
        );
        let (plan, job, settings) = f.submit_plan(draft).await;
        let scraped = catalog::CatalogQuery {
            stage: "scraped".into(),
            limit: 50,
            ..Default::default()
        };
        let before = catalog::media(&f.app, &scraped).await.unwrap();
        assert_eq!(before.total, 1);
        assert_eq!(before.items[0].activity, "organize_queued");
        assert!(
            plan.operations
                .iter()
                .all(|op| !Path::new(&op.target).exists())
        );
        assert_eq!(db::reconcile_restored(&f.app.db).await.unwrap(), 0);
        organize::execute(&f.app, &job, &plan.id, &settings)
            .await
            .unwrap();
        let completed = organize::load(&f.app.db, &plan.id).await.unwrap();
        assert_eq!(completed.status, "completed");
        let (jobs, _) = catalog::jobs(
            &f.app,
            &catalog::CatalogQuery {
                plan_id: plan.id.clone(),
                limit: 1,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(jobs[0].target_names[&plan.id], "ABC-123-CD1.mkv");
        for op in completed.operations.iter().filter(|op| op.source.is_some()) {
            assert_eq!(
                Path::new(op.source.as_deref().unwrap()).exists(),
                mode == "copy"
            );
            if completed.native_move_targets.contains(&op.target) {
                assert!(op.digest.is_none());
            } else {
                assert_eq!(
                    op.digest,
                    Some(organize::digest(Path::new(&op.target)).unwrap())
                );
            }
        }
        for input in &completed.inputs {
            assert_eq!(
                input.digest,
                Some(organize::digest(Path::new(&input.path)).unwrap())
            );
        }
        let status: String =
            sqlx::query_scalar("SELECT status FROM steps WHERE job_id=? AND name='organize:files'")
                .bind(&job.id)
                .fetch_one(&f.app.db)
                .await
                .unwrap();
        assert_eq!(status, "succeeded");
        let after = catalog::media(
            &f.app,
            &catalog::CatalogQuery {
                stage: "in_library".into(),
                limit: 50,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let is_indexed = mode != "metadata_only";
        assert_eq!(after.total, i64::from(is_indexed));
        let summary = catalog::summary(&f.app, &scraped).await.unwrap();
        assert_eq!(
            summary["stage_counts"][if is_indexed { "in_library" } else { "scraped" }],
            1
        );
    }
}

#[tokio::test]
async fn catalog_lists_scrape_progress_separately_from_stage_and_review() {
    use ottertrove_engine::catalog;

    let f = Fixture::new("copy").await;
    sqlx::query("UPDATE media SET metadata='{}', reviewed=? WHERE id=?")
        .bind(json!({"title":"手工标题"}).to_string())
        .bind(&f.media)
        .execute(&f.app.db)
        .await
        .unwrap();
    let (job, _) = scheduler::submit(
        &f.app,
        JobRequest::Scrape {
            media_ids: vec![f.media.clone()],
        },
        &id(),
    )
    .await
    .unwrap();
    let query = catalog::CatalogQuery {
        stage: "not_scraped".into(),
        limit: 50,
        ..Default::default()
    };
    let queued = catalog::media(&f.app, &query).await.unwrap();
    assert_eq!(queued.total, 1);
    assert_eq!(queued.items[0].phase, "review");
    assert_eq!(queued.items[0].activity, "scrape_queued");
    sqlx::query("UPDATE jobs SET status='running' WHERE id=?")
        .bind(&job)
        .execute(&f.app.db)
        .await
        .unwrap();
    assert_eq!(
        catalog::media(&f.app, &query).await.unwrap().items[0].activity,
        "scrape_queued"
    );
    sqlx::query("INSERT INTO steps(job_id,name,status,detail) VALUES(?,?,'running','{}')")
        .bind(job)
        .bind(&f.media)
        .execute(&f.app.db)
        .await
        .unwrap();
    let running = catalog::media(&f.app, &query).await.unwrap();
    assert_eq!(running.items[0].stage, "not_scraped");
    assert_eq!(running.items[0].activity, "scraping");
}

#[tokio::test]
async fn already_scraped_video_can_be_organized_while_its_batch_is_running() {
    for concurrency in [1, 2] {
        check_progressive_organization(concurrency).await;
    }
}

async fn check_progressive_organization(concurrency: usize) {
    use ottertrove_engine::catalog::{self, CatalogQuery};
    let mut f = Fixture::new("copy").await;
    let other = id();
    sqlx::query("INSERT INTO media(id,library_id,identifier,group_key) VALUES(?,?,'ABC-124',?)")
        .bind(&other)
        .bind(&f.library.id)
        .bind(id())
        .execute(&f.app.db)
        .await
        .unwrap();
    let mut settings = db::settings(&f.app.db).await.unwrap().1;
    settings.sources = vec!["avwiki".into()];
    settings.concurrency = concurrency;
    sqlx::query("UPDATE settings SET value=?")
        .bind(serde_json::to_string(&settings).unwrap())
        .execute(&f.app.db)
        .await
        .unwrap();
    let script = f._temp.path().join("scrape_batch.py");
    fs::write(&script, r#"import json, pathlib, sys, time
for line in sys.stdin:
    req = json.loads(line)
    assert req["method"] == "scrape"
    if req["params"]["identifier"] == "ABC-124":
        gate = pathlib.Path(__file__).with_name("finish-scrape")
        for _ in range(300):
            if gate.exists(): break
            time.sleep(0.02)
    print(json.dumps({"id": req["id"], "jsonrpc": "2.0", "protocol_version": 2, "result": {"status": "ok", "data": {"title": "Source title"}}}), flush=True)
"#).unwrap();
    f.app.worker = worker::Pool::new(
        std::env::var("OTTERTROVE_TEST_PYTHON").unwrap_or_else(|_| "python".into()),
        script,
    );
    let (batch, _) = scheduler::submit(
        &f.app,
        JobRequest::Scrape {
            media_ids: vec![f.media.clone(), other.clone()],
        },
        &id(),
    )
    .await
    .unwrap();
    let runner = tokio::spawn(scheduler::run(f.app.clone()));
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let activity = catalog::media(
                &f.app,
                &CatalogQuery {
                    limit: 50,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
            if activity
                .items
                .iter()
                .any(|row| row.media.id == other && row.activity == "scraping")
            {
                let first = activity
                    .items
                    .iter()
                    .find(|row| row.media.id == f.media)
                    .unwrap();
                assert_eq!(first.stage, "scraped");
                assert_eq!(first.activity, "");
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let preview = organize::preview(&f.app, &f.media).await.unwrap();
    let (plan, job, _) = f.submit_plan(preview).await;
    if concurrency == 2 {
        assert_eq!(finished(&f.app, &job.id).await.status, "succeeded");
    } else {
        let queued: String = sqlx::query_scalar("SELECT status FROM jobs WHERE id=?")
            .bind(&job.id)
            .fetch_one(&f.app.db)
            .await
            .unwrap();
        assert_eq!(queued, "queued");
    }
    let status: String = sqlx::query_scalar("SELECT status FROM jobs WHERE id=?")
        .bind(&batch)
        .fetch_one(&f.app.db)
        .await
        .unwrap();
    assert_eq!(status, "running");
    if concurrency == 2 {
        sqlx::query("UPDATE jobs SET cancel_requested=1 WHERE id=?")
            .bind(&batch)
            .execute(&f.app.db)
            .await
            .unwrap();
    }
    fs::write(f._temp.path().join("finish-scrape"), b"").unwrap();
    if concurrency == 2 {
        assert_eq!(finished(&f.app, &batch).await.status, "cancelled");
        let response = api::router(f.app.clone(), f._temp.path().into())
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/jobs/{batch}/retry"))
                    .header("host", "127.0.0.1")
                    .header("authorization", "Bearer test-token")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), axum::http::StatusCode::ACCEPTED);
    }
    assert_eq!(
        finished(&f.app, &batch).await.result.unwrap()["succeeded"],
        2
    );
    assert_eq!(finished(&f.app, &job.id).await.status, "succeeded");
    assert_eq!(
        organize::load(&f.app.db, &plan.id).await.unwrap().status,
        "completed"
    );
    let scrapes: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM metadata_revisions WHERE media_id=? AND job_id=? AND reason='scrape'",
    )
    .bind(&f.media)
    .bind(&batch)
    .fetch_one(&f.app.db)
    .await
    .unwrap();
    assert_eq!(scrapes, 1);
    f.app.stop.cancel();
    runner.await.unwrap().unwrap();
}

#[cfg(windows)]
#[tokio::test]
async fn native_same_volume_move_preserves_file_identity_across_recovery() {
    let f = Fixture::new("move").await;
    let video: String = sqlx::query_scalar(
        "SELECT path FROM files WHERE media_id=? AND kind='video' ORDER BY path LIMIT 1",
    )
    .bind(&f.media)
    .fetch_one(&f.app.db)
    .await
    .unwrap();
    let file = fs::OpenOptions::new().write(true).open(&video).unwrap();
    let size = 128 * 1024 * 1024;
    file.set_len(size).unwrap();
    drop(file);
    sqlx::query("UPDATE files SET size=?,modified=? WHERE path=?")
        .bind(size as i64)
        .bind(organize::modified(Path::new(&video)).unwrap())
        .bind(&video)
        .execute(&f.app.db)
        .await
        .unwrap();
    let draft = organize::preview(&f.app, &f.media).await.unwrap();
    let (plan, job, settings) = f.submit_plan(draft).await;
    let index = plan
        .operations
        .iter()
        .position(|op| op.source.as_deref() == Some(&video))
        .unwrap();
    let target = Path::new(&plan.operations[index].target);
    assert!(
        plan.native_move_targets
            .contains(&plan.operations[index].target)
    );
    let before = std::time::Instant::now();
    organize::execute(&f.app, &job, &plan.id, &settings)
        .await
        .unwrap();
    let j: (Option<String>, String) =
        sqlx::query_as("SELECT digest,detail FROM operations WHERE plan_id=? AND position=?")
            .bind(&plan.id)
            .bind(index as i64)
            .fetch_one(&f.app.db)
            .await
            .unwrap();
    assert!(j.0.is_none() && j.1.contains("native_move"));
    assert!(!Path::new(&video).exists());
    assert_eq!(fs::metadata(target).unwrap().len(), size);
    assert!(
        !target
            .parent()
            .unwrap()
            .join(format!(".ottertrove-{}-{}.part", plan.id, index))
            .exists()
    );
    assert_eq!(db::reconcile_restored(&f.app.db).await.unwrap(), 0);
    eprintln!(
        "128 MiB same-volume move including sidecars and index: {:?}",
        before.elapsed()
    );
}

#[cfg(windows)]
#[tokio::test]
async fn native_move_recovers_after_publication_and_refuses_replaced_target() {
    for replaced in [false, true] {
        let f = Fixture::new("move").await;
        let draft = organize::preview(&f.app, &f.media).await.unwrap();
        let (plan, job, settings) = f.submit_plan(draft).await;
        let evidence: sqlx::types::Json<std::collections::BTreeMap<usize, serde_json::Value>> =
            sqlx::query_scalar("SELECT value->'$.native_move_evidence' FROM plans WHERE id=?")
                .bind(&plan.id)
                .fetch_one(&f.app.db)
                .await
                .unwrap();
        let first = *evidence.keys().next().unwrap();
        let source = Path::new(plan.operations[first].source.as_deref().unwrap());
        let target = Path::new(&plan.operations[first].target);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        if replaced {
            fs::copy(source, target).unwrap();
        } else {
            fs::hard_link(source, target).unwrap();
        }
        for (index, identity) in evidence.0 {
            sqlx::query("INSERT INTO operations(plan_id,position,status,detail) VALUES(?,?,?,?)")
                .bind(&plan.id)
                .bind(index as i64)
                .bind(if index == first {
                    "publishing"
                } else {
                    "preparing"
                })
                .bind(json!({"native_move":identity}).to_string())
                .execute(&f.app.db)
                .await
                .unwrap();
        }
        let result = organize::execute(&f.app, &job, &plan.id, &settings).await;
        assert_eq!(result.is_err(), replaced, "{result:?}");
        assert_eq!(source.exists(), replaced);
        assert!(target.exists());
    }
}

#[cfg(windows)]
#[tokio::test]
async fn windows_move_between_test_volumes_copies_and_verifies_before_removal() {
    let Some(other_volume) = std::env::var_os("OTTERTROVE_TEST_OTHER_VOLUME") else {
        return;
    };
    let f = Fixture::new("move").await;
    let output = tempfile::tempdir_in(other_volume).unwrap();
    let root = fs::canonicalize(output.path()).unwrap();
    sqlx::query("UPDATE media_libraries SET path=? WHERE is_default=1")
        .bind(root.to_string_lossy().as_ref())
        .execute(&f.app.db)
        .await
        .unwrap();
    let video: String = sqlx::query_scalar(
        "SELECT path FROM files WHERE media_id=? AND kind='video' ORDER BY path LIMIT 1",
    )
    .bind(&f.media)
    .fetch_one(&f.app.db)
    .await
    .unwrap();
    let file = fs::OpenOptions::new().write(true).open(&video).unwrap();
    let size = 128 * 1024 * 1024;
    file.set_len(size).unwrap();
    drop(file);
    sqlx::query("UPDATE files SET size=?,modified=? WHERE path=?")
        .bind(size as i64)
        .bind(organize::modified(Path::new(&video)).unwrap())
        .bind(&video)
        .execute(&f.app.db)
        .await
        .unwrap();
    let preview = organize::preview(&f.app, &f.media).await.unwrap();
    assert!(preview.native_move_targets.is_empty());
    let (plan, job, settings) = f.submit_plan(preview).await;
    let before = std::time::Instant::now();
    organize::execute(&f.app, &job, &plan.id, &settings)
        .await
        .unwrap();
    let completed = organize::load(&f.app.db, &plan.id).await.unwrap();
    let op = completed
        .operations
        .iter()
        .find(|op| op.source.as_deref() == Some(&video))
        .unwrap();
    assert!(!Path::new(&video).exists());
    assert_eq!(fs::metadata(&op.target).unwrap().len(), size);
    assert_eq!(
        op.digest,
        Some(organize::digest(Path::new(&op.target)).unwrap())
    );
    eprintln!(
        "128 MiB cross-volume move including sidecars and index: {:?}",
        before.elapsed()
    );
}

#[tokio::test]
async fn deferred_digest_plan_rejects_source_modified_after_approval() {
    let f = Fixture::new("move").await;
    let draft = organize::preview(&f.app, &f.media).await.unwrap();
    let (plan, job, settings) = f.submit_plan(draft).await;
    let source = Path::new(plan.operations[0].source.as_deref().unwrap());
    fs::write(source, b"source changed after approval").unwrap();
    assert!(
        organize::execute(&f.app, &job, &plan.id, &settings)
            .await
            .is_err()
    );
    assert!(source.exists());
    assert!(
        plan.operations
            .iter()
            .all(|op| !Path::new(&op.target).exists())
    );
}

#[tokio::test]
async fn skip_source_verification_allows_changed_source() {
    let f = Fixture::new("copy").await;
    let (_, mut settings) = db::settings(&f.app.db).await.unwrap();
    settings.skip_source_verification = true;
    sqlx::query("UPDATE settings SET value=?")
        .bind(serde_json::to_string(&settings).unwrap())
        .execute(&f.app.db)
        .await
        .unwrap();

    let draft = organize::create(&f.app, &f.media).await.unwrap();
    assert!(
        draft
            .operations
            .iter()
            .filter(|operation| operation.source.is_some())
            .all(|operation| operation.digest.is_none())
    );
    let (plan, job, settings) = f.submit_plan(draft).await;
    let source = Path::new(plan.operations[0].source.as_deref().unwrap());
    fs::write(source, b"changed after plan").unwrap();

    organize::execute(&f.app, &job, &plan.id, &settings)
        .await
        .unwrap();
    let target = Path::new(&plan.operations[0].target);
    assert_eq!(fs::read(target).unwrap(), b"changed after plan");
}

#[tokio::test]
async fn one_engine_per_directory_and_wal_backup() {
    let f = Fixture::new("copy").await;
    assert!(db::open(&f.app.data).await.is_err());
    let backup = f.app.data.join("snapshot.sqlite3");
    db::backup(&f.app.db, &backup).await.unwrap();
    let db = sqlx::SqlitePool::connect_with(
        sqlx::sqlite::SqliteConnectOptions::new()
            .filename(backup)
            .read_only(true),
    )
    .await
    .unwrap();
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM media")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(count, 1);
    db.close().await;
}

#[tokio::test]
async fn download_backup_streams_an_authenticated_snapshot_and_cleans_up() {
    use axum::{
        body::{Body, to_bytes},
        http::{Request, StatusCode, header},
    };

    let f = Fixture::new("copy").await;
    let router = api::router(f.app.clone(), f._temp.path().into());
    let request = || Request::post("/api/v1/backup/download").header(header::HOST, "127.0.0.1");
    let response = router
        .clone()
        .oneshot(request().body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let authenticated = || {
        request()
            .header(header::AUTHORIZATION, "Bearer test-token")
            .body(Body::empty())
            .unwrap()
    };
    let response = router.clone().oneshot(authenticated()).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let length: usize = response.headers()[header::CONTENT_LENGTH]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    let bytes = to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    assert_eq!(bytes.len(), length);
    let path = f._temp.path().join("exported.sqlite3");
    fs::write(&path, bytes).unwrap();
    let snapshot = sqlx::SqlitePool::connect_with(
        sqlx::sqlite::SqliteConnectOptions::new()
            .filename(path)
            .read_only(true),
    )
    .await
    .unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT identifier FROM media WHERE id=?")
            .bind(&f.media)
            .fetch_one(&snapshot)
            .await
            .unwrap(),
        "ABC-123"
    );
    snapshot.close().await;
    assert!(!f.app.data.join("backups").exists());

    let dropped = router.oneshot(authenticated()).await.unwrap();
    assert_eq!(dropped.status(), StatusCode::OK);
    drop(dropped);
    assert!(!fs::read_dir(&f.app.data).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".backup-export-")
    }));
}

#[tokio::test]
async fn scanning_restores_extensions_cid_and_unknown_review_without_filename_queries() {
    let f = Fixture::empty().await;
    let (_, settings) = db::settings(&f.app.db).await.unwrap();
    assert_eq!(settings.scanner.extensions.len(), 19);
    for (index, extension) in settings.scanner.extensions.iter().enumerate() {
        fs::write(
            Path::new(&f.library.root).join(format!("ABC-{}.{}", 100 + index, extension)),
            b"test",
        )
        .unwrap();
    }
    fs::write(Path::new(&f.library.root).join("ipx00120.mp4"), b"CID").unwrap();
    fs::write(
        Path::new(&f.library.root).join("unidentified film.mp4"),
        b"unknown",
    )
    .unwrap();
    f.scan().await.unwrap();
    let all: Vec<Media> = sqlx::query_as("SELECT * FROM media")
        .fetch_all(&f.app.db)
        .await
        .unwrap();
    assert_eq!(all.len(), 21);
    let cid = all.iter().find(|m| m.identifier == "ipx00120").unwrap();
    assert_eq!(
        cid.identification.kind,
        ottertrove_engine::identifier::IdentifierKind::Cid
    );
    assert_eq!(cid.identification.dvd_ids, vec!["IPX-120"]);
    let unknown = all.iter().find(|m| m.identifier.is_empty()).unwrap();
    assert_eq!(unknown.grouping_state, "needs_review");
    assert!(organize::create(&f.app, &unknown.id).await.is_err());
    assert_eq!(
        scheduler::identifier(Path::new("N房间 UUS75.COM.mp4")),
        "UUS-075"
    );
}

#[test]
fn every_historical_identifier_case_has_an_explicit_rule_conclusion() {
    let corpus = include_str!("fixtures/testdata_avid.txt");
    let mut accepted = 0;
    let mut ignored = 0;
    let mut changed_padding = 0;
    for (index, line) in corpus.lines().enumerate() {
        let columns: Vec<_> = line.split('\t').collect();
        assert!(columns.len() >= 2, "invalid corpus line {}", index + 1);
        if columns.get(2).is_some_and(|v| !v.is_empty()) {
            ignored += 1;
            continue;
        }
        let actual = scheduler::identifier(Path::new(columns[0]));
        let expected = columns[1].to_uppercase();
        // Historical two-digit expectations intentionally use today's >=3 digit rule.
        let normalized = match index + 1 {
            59 | 60 | 62 | 96 | 146 | 302..=306 => "MCBD-006".to_string(),
            145 | 300 | 301 => "MCB-006".to_string(),
            358 => "UUS-075".to_string(),
            371..=373 => "PART-035".to_string(),
            _ => expected.clone(),
        };
        assert_eq!(
            actual,
            normalized,
            "historical identifier line {}",
            index + 1
        );
        if actual != expected {
            changed_padding += 1;
        }
        accepted += 1;
    }
    assert_eq!((accepted, ignored, changed_padding), (645, 8, 17));
}

#[test]
fn metadata_merge_and_source_routing_preserve_false_priority_and_classification_union() {
    use ottertrove_engine::{identifier, metadata, registry};
    assert_eq!(metadata::FIELDS.len(), 25);
    assert_eq!(registry::sources().len(), 18);
    let mut values = serde_json::Map::new();
    let mut origins = serde_json::Map::new();
    metadata::merge(
        &mut values,
        &mut origins,
        "first",
        json!({"title":"original","uncensored":false,"genre":["A","B"],"score":0})
            .as_object()
            .unwrap(),
    );
    metadata::merge(
        &mut values,
        &mut origins,
        "second",
        json!({"title":"later","uncensored":true,"genre":["B","C"],"score":9})
            .as_object()
            .unwrap(),
    );
    assert_eq!(values["title"], "original");
    assert_eq!(values["uncensored"], false);
    assert_eq!(values["score"], 0);
    assert_eq!(values["genre"], json!(["A", "B", "C"]));
    assert_eq!(origins["genre"], json!(["first", "second"]));
    let cid = identifier::parse_text("ipx00120");
    assert_eq!(
        registry::route("fanza", &cid).unwrap().canonical,
        "ipx00120"
    );
    assert_eq!(
        registry::route("javbus", &cid).unwrap().canonical,
        "IPX-120"
    );
    assert!(registry::route("fanza", &identifier::parse_text("FC2-123456")).is_none());
}

#[tokio::test]
async fn metadata_only_writes_sidecars_and_checks_frozen_video_inputs() {
    let f = Fixture::new("metadata_only").await;
    let (plan, job, settings) = f.plan_job().await;
    assert!(plan.operations.iter().all(|op| op.source.is_none()));
    assert_eq!(plan.inputs.len(), 3);
    let before: Vec<_> = plan
        .inputs
        .iter()
        .map(|input| {
            (
                input.path.clone(),
                organize::digest(Path::new(&input.path)).unwrap(),
            )
        })
        .collect();
    organize::execute(&f.app, &job, &plan.id, &settings)
        .await
        .unwrap();
    for (path, hash) in before {
        assert_eq!(organize::digest(Path::new(&path)).unwrap(), hash);
    }
    assert!(fs::read_dir(&f.output).unwrap().next().is_none());
    assert!(Path::new(&plan.operations[0].target).starts_with(&f.library.root));
    let f = Fixture::new("metadata_only").await;
    let (plan, job, settings) = f.plan_job().await;
    fs::write(&plan.inputs[0].path, b"changed input").unwrap();
    assert!(
        organize::execute(&f.app, &job, &plan.id, &settings)
            .await
            .is_err()
    );
    assert!(!Path::new(&plan.operations[0].target).exists());
}

#[tokio::test]
async fn all_naming_variables_nested_paths_and_full_nfo_semantics_are_preserved() {
    let f = Fixture::new("copy").await;
    let (_, mut settings) = db::settings(&f.app.db).await.unwrap();
    settings.naming = "{actress}/{year}/{num}".into();
    settings.output.video = Some("{num}.{title}".into());
    settings.output.nfo = "{num}.metadata".into();
    settings.output.custom_genres = vec!["{censor}".into()];
    settings.output.custom_tags = vec!["{producer}".into()];
    settings.validate().unwrap();
    sqlx::query("UPDATE settings SET value=?")
        .bind(serde_json::to_string(&settings).unwrap())
        .execute(&f.app.db)
        .await
        .unwrap();
    let metadata = json!({"title":"Example","ori_title":"Original","actress":["Example"],"actress_pics":{"Example":"https://example.test/photo.jpg"},"genre":["Genre"],"serial":"Series","preview_video":"https://example.test/trailer.mp4","cid":"abc00123","publish_date":"2024-05-06","producer":"Studio","uncensored":false});
    sqlx::query("UPDATE media SET metadata=?")
        .bind(metadata.to_string())
        .execute(&f.app.db)
        .await
        .unwrap();
    let values = ottertrove_engine::naming::values("ABC-123", &metadata, &settings);
    assert_eq!(values.len(), 14);
    assert!(ottertrove_engine::naming::validate("../{num}", true).is_err());
    assert!(ottertrove_engine::naming::validate("{unknown}", true).is_err());
    let mut literal = values.clone();
    literal.insert("title".into(), "value-{num}".into());
    assert_eq!(
        ottertrove_engine::naming::text("{title}", &literal).unwrap(),
        "value-{num}"
    );
    let plan = organize::create(&f.app, &f.media).await.unwrap();
    assert!(
        plan.operations
            .iter()
            .any(|op| op.target.ends_with("ABC-123.metadata.nfo"))
    );
    assert!(plan.operations[0].target.contains("2024"));
    let nfo = plan
        .operations
        .iter()
        .find(|op| op.kind == "nfo")
        .unwrap()
        .content
        .as_ref()
        .unwrap();
    for expected in [
        "<set><name>Series</name></set>",
        "<thumb>https://example.test/photo.jpg</thumb>",
        "<trailer>https://example.test/trailer.mp4</trailer>",
        "type=\"num\" default=\"true\"",
        "type=\"cid\"",
        "<tag>Studio</tag>",
        "<genre>有码</genre>",
        "<country>日本</country>",
    ] {
        assert!(nfo.contains(expected), "missing {expected}");
    }
}

#[tokio::test]
async fn optional_asset_failure_is_visible_and_required_asset_failure_retains_sources() {
    for required in [false, true] {
        let f = Fixture::new("move").await;
        let (_, mut settings) = db::settings(&f.app.db).await.unwrap();
        settings.poster = true;
        settings.output.art_required = required;
        sqlx::query("UPDATE settings SET value=?")
            .bind(serde_json::to_string(&settings).unwrap())
            .execute(&f.app.db)
            .await
            .unwrap();
        sqlx::query("UPDATE media SET metadata='{\"title\":\"Example\",\"cover\":\"https://example.invalid/cover.jpg\"}'").execute(&f.app.db).await.unwrap();
        let (plan, job, settings) = f.plan_job().await;
        let result = organize::execute(&f.app, &job, &plan.id, &settings).await;
        if required {
            assert!(result.is_err());
        } else {
            assert!(!result.unwrap()["warnings"].as_array().unwrap().is_empty());
        }
        for op in plan.operations {
            if let Some(source) = op.source {
                assert_eq!(Path::new(&source).exists(), required);
            }
        }
    }
}

#[tokio::test]
async fn explicit_clear_unlock_and_all_metadata_fields_have_review_history() {
    use axum::{
        body::{Body, to_bytes},
        http::{Request, StatusCode},
    };
    let f = Fixture::new("copy").await;
    let router = api::router(f.app.clone(), f._temp.path().into());
    let cleared = json!({"title":"","uncensored":false,"magnet":["magnet:?xt=example"],"actress_pics":{"Example":"https://example.test/actor.jpg"}});
    let mut revision = 1;
    for body in [
        json!({"revision":revision,"fields":cleared}),
        json!({"revision":revision+1,"fields":{},"unlock":["title"]}),
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/media/{}/review", f.media))
                    .header("host", "127.0.0.1")
                    .header("authorization", "Bearer test-token")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let saved: serde_json::Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1024 * 1024).await.unwrap())
                .unwrap();
        if revision == 1 {
            assert_eq!(saved["reviewed"]["title"], "");
        } else {
            assert!(saved["reviewed"].get("title").is_none());
        }
        assert_eq!(saved["reviewed"]["uncensored"], false);
        revision += 1;
    }
    let rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM metadata_revisions WHERE media_id=? AND reason='review'",
    )
    .bind(&f.media)
    .fetch_one(&f.app.db)
    .await
    .unwrap();
    assert_eq!(rows, 2);
    assert_eq!(
        organize::effective(&db::media(&f.app.db, &f.media).await.unwrap())["title"],
        "A & B <test>"
    );
}

#[tokio::test]
async fn scan_includes_small_continuation_but_marks_versions_and_bad_disc_sequences() {
    let f = Fixture::empty().await;
    for name in [
        "ABC-100-CD1.mkv",
        "ABC-100-CD2.mkv",
        "ABC-100-CD2.zh-CN.srt",
        "ABC-200.mp4",
        "ABC-200.mkv",
        "ABC-300-CD1.mkv",
        "ABC-300-CD3.mkv",
        "ABC-400-CD1.mkv",
        "ABC-400-part1.mkv",
        "ABC-500.idx",
        "ABC-500.mp4",
    ] {
        fs::write(
            Path::new(&f.library.root).join(name),
            vec![0; if name == "ABC-100-CD2.mkv" { 1 } else { 1000 }],
        )
        .unwrap();
    }
    let (_, mut settings) = db::settings(&f.app.db).await.unwrap();
    settings.minimum_size = 500;
    sqlx::query("UPDATE settings SET value=?")
        .bind(serde_json::to_string(&settings).unwrap())
        .execute(&f.app.db)
        .await
        .unwrap();
    let result = f.scan().await.unwrap();
    assert_eq!(result["files"], 11);
    let all: Vec<Media> = sqlx::query_as("SELECT * FROM media")
        .fetch_all(&f.app.db)
        .await
        .unwrap();
    let valid = all.iter().find(|m| m.identifier == "ABC-100").unwrap();
    assert_eq!(valid.grouping_state, "ready");
    let files = db::files(&f.app.db, &valid.id).await.unwrap();
    assert_eq!(files.len(), 3);
    assert!(
        files
            .iter()
            .any(|f| f.language.as_deref() == Some("zh-CN") && f.disc == Some(2))
    );
    for ident in ["ABC-200", "ABC-300", "ABC-400", "ABC-500"] {
        assert_eq!(
            all.iter()
                .find(|m| m.identifier == ident)
                .unwrap()
                .grouping_state,
            "needs_review"
        );
    }
}

#[tokio::test]
async fn unavailable_scan_records_error_without_marking_files_missing() {
    let f = Fixture::new("copy").await;
    fs::rename(&f.library.root, format!("{}-offline", f.library.root)).unwrap();
    assert!(f.scan().await.is_err());
    let missing: i64 = sqlx::query_scalar("SELECT count(*) FROM files WHERE presence='missing'")
        .fetch_one(&f.app.db)
        .await
        .unwrap();
    assert_eq!(missing, 0);
    let errors: i64 =
        sqlx::query_scalar("SELECT count(*) FROM scan_errors WHERE kind='root_unavailable'")
            .fetch_one(&f.app.db)
            .await
            .unwrap();
    assert_eq!(errors, 1);
}

#[tokio::test]
async fn rescan_preserves_uuid_tracks_missing_sources_and_respects_manual_versions() {
    let f = Fixture::empty().await;
    for name in ["ABC-200.mp4", "ABC-200.mkv"] {
        fs::write(Path::new(&f.library.root).join(name), b"version").unwrap();
    }
    f.scan().await.unwrap();
    let media: Media = sqlx::query_as("SELECT * FROM media")
        .fetch_one(&f.app.db)
        .await
        .unwrap();
    let files = db::files(&f.app.db, &media.id).await.unwrap();
    let repaired = ottertrove_engine::grouping::repair(
        &f.app,
        &media.id,
        ottertrove_engine::grouping::GroupRepair {
            revision: media.revision,
            files: files
                .iter()
                .enumerate()
                .map(|(i, f)| ottertrove_engine::grouping::FileAssignment {
                    file_id: f.id.clone(),
                    group: Some(i as u32),
                    disc: None,
                    language: None,
                })
                .collect(),
        },
    )
    .await
    .unwrap();
    assert_eq!(repaired.len(), 2);
    assert_eq!(repaired[0].id, media.id);
    f.scan().await.unwrap();
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM media")
        .fetch_one(&f.app.db)
        .await
        .unwrap();
    assert_eq!(count, 2);
    for media in &repaired {
        assert_eq!(db::files(&f.app.db, &media.id).await.unwrap().len(), 1);
    }
    fs::remove_file(&files[0].path).unwrap();
    f.scan().await.unwrap();
    let presence: String = sqlx::query_scalar("SELECT presence FROM files WHERE id=?")
        .bind(&files[0].id)
        .fetch_one(&f.app.db)
        .await
        .unwrap();
    assert_eq!(presence, "missing");
}

#[tokio::test]
async fn organized_products_do_not_create_new_media_on_rescan() {
    for mode in ["copy", "move", "hardlink"] {
        let f = Fixture::new(mode).await;
        let (plan, job, settings) = f.plan_job().await;
        organize::execute(&f.app, &job, &plan.id, &settings)
            .await
            .unwrap();
        f.scan().await.unwrap();
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM media")
            .fetch_one(&f.app.db)
            .await
            .unwrap();
        assert_eq!(count, 1);
        assert!(db::media(&f.app.db, &f.media).await.unwrap().organized);
        assert!(
            db::files(&f.app.db, &f.media)
                .await
                .unwrap()
                .iter()
                .all(|f| f.presence == "present")
        );
    }
}

#[tokio::test]
async fn frozen_plan_resumes_after_settings_change_and_keeps_move_semantics() {
    let f = Fixture::new("move").await;
    let (plan, job, mut current) = f.plan_job().await;
    let op = &plan.operations[0];
    let target = Path::new(&op.target);
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::copy(op.source.as_ref().unwrap(), target).unwrap();
    sqlx::query(
        "INSERT INTO operations(plan_id,position,status,digest) VALUES(?,0,'publishing',?)",
    )
    .bind(&plan.id)
    .bind(&op.digest)
    .execute(&f.app.db)
    .await
    .unwrap();
    sqlx::query("UPDATE plans SET status='needs_attention' WHERE id=?")
        .bind(&plan.id)
        .execute(&f.app.db)
        .await
        .unwrap();
    current.mode = "copy".into();
    sqlx::query("UPDATE settings SET revision=revision+1,value=?")
        .bind(serde_json::to_string(&current).unwrap())
        .execute(&f.app.db)
        .await
        .unwrap();
    organize::execute(&f.app, &job, &plan.id, &current)
        .await
        .unwrap();
    for op in plan.operations {
        assert!(Path::new(&op.target).exists());
        if let Some(source) = op.source {
            assert!(!Path::new(&source).exists());
        }
    }
}

#[tokio::test]
async fn stale_confirmed_and_cancelled_plans_have_an_abandon_exit() {
    let f = Fixture::new("copy").await;
    let (plan, job, _) = f.plan_job().await;
    sqlx::query("UPDATE settings SET revision=revision+1")
        .execute(&f.app.db)
        .await
        .unwrap();
    assert!(organize::validate(&f.app, &plan, false).await.is_err());
    assert_eq!(
        organize::abandon(&f.app, &plan.id).await.unwrap().status,
        "abandoned"
    );
    let status: String = sqlx::query_scalar("SELECT status FROM jobs WHERE id=?")
        .bind(&job.id)
        .fetch_one(&f.app.db)
        .await
        .unwrap();
    assert_eq!(status, "cancelled");
    let next = organize::create(&f.app, &f.media).await.unwrap();
    organize::confirm(&f.app, &next.id).await.unwrap();
    organize::abandon(&f.app, &next.id).await.unwrap();
    let reservations: i64 = sqlx::query_scalar("SELECT count(*) FROM path_reservations")
        .fetch_one(&f.app.db)
        .await
        .unwrap();
    assert_eq!(reservations, 0);
}

#[tokio::test]
async fn journal_effects_cannot_be_abandoned_or_reviewed() {
    let f = Fixture::new("move").await;
    let (plan, _, _) = f.plan_job().await;
    sqlx::query(
        "INSERT INTO operations(plan_id,position,status,digest) VALUES(?,0,'publishing',?)",
    )
    .bind(&plan.id)
    .bind(&plan.operations[0].digest)
    .execute(&f.app.db)
    .await
    .unwrap();
    sqlx::query("UPDATE plans SET status='needs_attention' WHERE id=?")
        .bind(&plan.id)
        .execute(&f.app.db)
        .await
        .unwrap();
    assert!(organize::abandon(&f.app, &plan.id).await.is_err());
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    let response = api::router(f.app.clone(), f._temp.path().into())
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/v1/media/{}/review", f.media))
                .header("host", "127.0.0.1")
                .header("authorization", "Bearer test-token")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"revision":1,"fields":{"title":"changed"}}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn cancelled_copy_can_discard_verified_staging_and_preview_a_move() {
    let f = Fixture::new("copy").await;
    let (plan, job, mut settings) = f.plan_job().await;
    let op = &plan.operations[0];
    let source = Path::new(op.source.as_deref().unwrap());
    let target = Path::new(&op.target);
    let parent = target.parent().unwrap();
    fs::create_dir_all(parent).unwrap();
    let stage = parent.join(format!(".ottertrove-{}-0.part", plan.id));
    let original = fs::read(source).unwrap();
    let before_reset = db::media(&f.app.db, &f.media).await.unwrap();
    fs::copy(source, &stage).unwrap();
    sqlx::query("INSERT INTO operations(plan_id,position,status,digest) VALUES(?,0,'prepared',?)")
        .bind(&plan.id)
        .bind(&op.digest)
        .execute(&f.app.db)
        .await
        .unwrap();
    sqlx::query("UPDATE plans SET status='needs_attention' WHERE id=?")
        .bind(&plan.id)
        .execute(&f.app.db)
        .await
        .unwrap();
    sqlx::query("UPDATE jobs SET status='needs_attention',cancel_requested=1 WHERE id=?")
        .bind(&job.id)
        .execute(&f.app.db)
        .await
        .unwrap();
    let list = ottertrove_engine::catalog::media(
        &f.app,
        &ottertrove_engine::catalog::CatalogQuery {
            limit: 50,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(list.items[0].activity, "organize_attention");
    assert_eq!(
        list.items[0].activity_plan_id.as_deref(),
        Some(plan.id.as_str())
    );
    assert_eq!(
        list.items[0].activity_job_id.as_deref(),
        Some(job.id.as_str())
    );

    fs::write(&stage, vec![0; original.len()]).unwrap();
    assert!(organize::abandon(&f.app, &plan.id).await.is_err());
    assert!(stage.exists());
    fs::copy(source, &stage).unwrap();

    settings.mode = "move".into();
    sqlx::query("UPDATE settings SET revision=revision+1,value=?")
        .bind(serde_json::to_string(&settings).unwrap())
        .execute(&f.app.db)
        .await
        .unwrap();
    let request = JobRequest::ResetOrganize {
        plan_id: plan.id.clone(),
        preview: true,
    };
    let lock = f.app.executions.lock(&f.media).await;
    let (reset_id, created) = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        scheduler::submit(&f.app, request.clone(), &id()),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(created);
    assert_eq!(
        scheduler::submit(&f.app, request, &id()).await.unwrap(),
        (reset_id.clone(), false)
    );
    assert!(stage.exists());
    assert!(
        scheduler::submit(
            &f.app,
            JobRequest::Organize {
                plan_id: plan.id.clone()
            },
            &id()
        )
        .await
        .is_err()
    );
    // Simulate an interrupted worker. The durable reset can be replayed safely.
    sqlx::query("UPDATE jobs SET status='running' WHERE id=?")
        .bind(&reset_id)
        .execute(&f.app.db)
        .await
        .unwrap();
    drop(lock);
    let runner = tokio::spawn(scheduler::run(f.app.clone()));
    let reset = finished(&f.app, &reset_id).await;
    f.app.stop.cancel();
    runner.await.unwrap().unwrap();
    assert_eq!(reset.status, "succeeded", "{:?}", reset.error);
    let result = reset.result.unwrap();
    assert_eq!(result["preview_plan_id"], reset_id);
    let next = organize::load(&f.app.db, &reset_id).await.unwrap();
    assert_eq!(next.mode, "move");
    assert_eq!(
        organize::load(&f.app.db, &plan.id).await.unwrap().status,
        "abandoned"
    );
    assert!(!stage.exists());
    assert!(!target.exists());
    assert_eq!(fs::read(source).unwrap(), original);
    let after_reset = db::media(&f.app.db, &f.media).await.unwrap();
    assert_eq!(after_reset.revision, before_reset.revision);
    assert_eq!(after_reset.metadata, before_reset.metadata);
    assert_eq!(after_reset.reviewed, before_reset.reviewed);
    assert_eq!(
        organize::abandon(&f.app, &plan.id).await.unwrap().status,
        "abandoned"
    );
    db::finish(
        &f.app.db,
        &job.id,
        "needs_attention",
        serde_json::Value::Null,
        None,
    )
    .await
    .unwrap();
    let old_job: Job = sqlx::query_as("SELECT * FROM jobs WHERE id=?")
        .bind(job.id)
        .fetch_one(&f.app.db)
        .await
        .unwrap();
    assert_eq!(old_job.status, "cancelled");
    organize::confirm(&f.app, &next.id).await.unwrap();
}

#[tokio::test]
async fn hash_and_file_execution_do_not_acquire_global_write_lock() {
    let f = Fixture::new("copy").await;
    let _write_guard = f.app.writes.lock().await;
    let run = async {
        let (plan, job, settings) = f.plan_job().await;
        organize::execute(&f.app, &job, &plan.id, &settings)
            .await
            .unwrap();
    };
    tokio::time::timeout(std::time::Duration::from_secs(5), run)
        .await
        .unwrap();
}

#[tokio::test]
async fn output_reservation_is_atomic_across_different_media() {
    let f = Fixture::new("copy").await;
    let first = organize::create(&f.app, &f.media).await.unwrap();
    let other = id();
    sqlx::query("INSERT INTO media(id,library_id,identifier,group_key,metadata) SELECT ?,library_id,identifier,?,metadata FROM media WHERE id=?")
        .bind(&other).bind(id()).bind(&f.media).execute(&f.app.db).await.unwrap();
    let mut second = first.clone();
    second.id = id();
    second.media_id = other;
    second.media_revision = 1;
    sqlx::query("INSERT INTO plans(id,media_id,media_revision,config_revision,status,value,config) SELECT ?,?,1,config_revision,'draft',?,config FROM plans WHERE id=?")
        .bind(&second.id).bind(&second.media_id).bind(serde_json::to_string(&second).unwrap())
        .bind(&first.id).execute(&f.app.db).await.unwrap();
    let (a, b) = tokio::join!(
        organize::confirm(&f.app, &first.id),
        organize::confirm(&f.app, &second.id)
    );
    assert_ne!(a.is_ok(), b.is_ok());
    let confirmed: i64 = sqlx::query_scalar("SELECT count(*) FROM plans WHERE status='confirmed'")
        .fetch_one(&f.app.db)
        .await
        .unwrap();
    assert_eq!(confirmed, 1);
}

#[tokio::test]
async fn fresh_install_uses_its_own_database_and_initializes_defaults() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    fs::create_dir(&data).unwrap();
    let other_database = data.join("javsp.sqlite3");
    fs::write(&other_database, b"separate database fixture").unwrap();

    let (pool, _lock) = db::open(&data).await.unwrap();
    db::validate_schema(&pool).await.unwrap();
    assert!(data.join(db::DATABASE_NAME).is_file());
    assert_eq!(
        fs::read(other_database).unwrap(),
        b"separate database fixture"
    );
    let (revision, settings) = db::settings(&pool).await.unwrap();
    assert_eq!(revision, 1);
    assert!(!settings.skip_source_verification);
    settings.validate().unwrap();
    assert!(
        !settings.suffix.keep && settings.suffix.write_nfo && settings.suffix.rules.len() == 12
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM libraries")
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
    assert!(
        ottertrove_engine::workflow::default_library(&pool)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM admin")
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn startup_rejects_an_incompatible_database_without_rewriting_it() {
    use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};

    for (application_id, version) in [(0, 0), (0x4f545452, 15)] {
        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join(db::DATABASE_NAME);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(&database)
                    .create_if_missing(true)
                    .journal_mode(SqliteJournalMode::Delete),
            )
            .await
            .unwrap();
        sqlx::raw_sql(&format!(
            "PRAGMA application_id={application_id}; PRAGMA user_version={version};
             CREATE TABLE sample(value TEXT); INSERT INTO sample VALUES('keep');"
        ))
        .execute(&pool)
        .await
        .unwrap();
        pool.close().await;

        let original = fs::read(&database).unwrap();
        let error = db::open(temp.path()).await.unwrap_err();
        assert!(error.to_string().contains("请指定空的数据目录"));
        assert!(
            fs::read(&database).unwrap() == original,
            "database bytes changed"
        );
        assert!(!db::has_database_sidecars(&database).unwrap());
    }
}

#[tokio::test]
async fn current_snapshot_preserves_retry_configuration_and_rejects_other_formats() {
    let f = Fixture::new("copy").await;
    let (_, settings) = db::settings(&f.app.db).await.unwrap();
    assert_eq!(
        decode_snapshot(&encode_snapshot(&settings).unwrap())
            .unwrap()
            .mode,
        "copy"
    );
    assert!(decode_snapshot(&serde_json::to_string(&settings).unwrap()).is_err());
    assert!(decode_snapshot(r#"{"format_version":99,"settings":{}}"#).is_err());
    let (job, _) = scheduler::submit(
        &f.app,
        JobRequest::Scan {
            library_id: f.library.id.clone(),
        },
        "snapshot",
    )
    .await
    .unwrap();
    sqlx::query("UPDATE jobs SET status='failed' WHERE id=?")
        .bind(&job)
        .execute(&f.app.db)
        .await
        .unwrap();
    sqlx::query("UPDATE settings SET revision=revision+1")
        .execute(&f.app.db)
        .await
        .unwrap();
    let original: String = sqlx::query_scalar("SELECT config FROM jobs WHERE id=?")
        .bind(&job)
        .fetch_one(&f.app.db)
        .await
        .unwrap();
    use axum::{body::Body, http::Request};
    let response = api::router(f.app.clone(), f._temp.path().into())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/jobs/{job}/retry"))
                .header("host", "127.0.0.1")
                .header("authorization", "Bearer test-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::ACCEPTED);
    let retried: String = sqlx::query_scalar("SELECT config FROM jobs WHERE id=?")
        .bind(&job)
        .fetch_one(&f.app.db)
        .await
        .unwrap();
    assert_eq!(original, retried);
}
#[tokio::test]
async fn idempotency_is_persistent_and_rejects_different_payload() {
    let f = Fixture::new("copy").await;
    let req = JobRequest::Scan {
        library_id: f.library.id.clone(),
    };
    let (a, new) = scheduler::submit(&f.app, req.clone(), "same-key")
        .await
        .unwrap();
    assert!(new);
    let (b, new) = scheduler::submit(&f.app, req, "same-key").await.unwrap();
    assert_eq!(a, b);
    assert!(!new);
    assert!(
        scheduler::submit(
            &f.app,
            JobRequest::Scrape {
                media_ids: vec![f.media]
            },
            "same-key"
        )
        .await
        .is_err()
    );
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM events WHERE job_id=? AND kind='job.created'")
            .bind(a)
            .fetch_one(&f.app.db)
            .await
            .unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn restore_cli_accepts_current_schema_and_reconciles_changed_files() {
    let f = Fixture::new("copy").await;
    sqlx::query("PRAGMA user_version=17")
        .execute(&f.app.db)
        .await
        .unwrap();
    assert!(db::validate_schema(&f.app.db).await.is_err());
    sqlx::query("PRAGMA user_version=16")
        .execute(&f.app.db)
        .await
        .unwrap();
    let (plan, job, settings) = f.plan_job().await;
    organize::execute(&f.app, &job, &plan.id, &settings)
        .await
        .unwrap();
    let snapshot = f._temp.path().join("backup.sqlite3");
    db::backup(&f.app.db, &snapshot).await.unwrap();
    fs::remove_file(&plan.operations[0].target).unwrap();
    f.app.db.close().await;
    drop(f._lock);
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ottertrove-engine"))
        .arg("restore")
        .arg("--data-dir")
        .arg(&f.app.data)
        .arg("--backup")
        .arg(&snapshot)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let response: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["plans_needing_attention"], 1);
    let (db, _lock) = db::open(&f.app.data).await.unwrap();
    assert_eq!(
        organize::load(&db, &plan.id).await.unwrap().status,
        "needs_attention"
    );
    let errors: i64 =
        sqlx::query_scalar("SELECT count(*) FROM restore_checks WHERE error IS NOT NULL")
            .fetch_one(&db)
            .await
            .unwrap();
    assert!(errors > 0);
    assert!(fs::read_dir(&f.app.data).unwrap().any(|p| {
        p.unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("before-restore-")
    }));
    db.close().await;
}

#[tokio::test]
async fn desktop_restore_checks_before_shutdown_and_keeps_a_recovery_copy() {
    let f = Fixture::new("copy").await;
    let (job, _) = scheduler::submit(
        &f.app,
        JobRequest::Scan {
            library_id: f.library.id.clone(),
        },
        "queued-at-backup",
    )
    .await
    .unwrap();
    let snapshot = f._temp.path().join("输入 备份.sqlite3");
    db::backup(&f.app.db, &snapshot).await.unwrap();
    let original_backup = fs::read(&snapshot).unwrap();
    sqlx::query("UPDATE libraries SET name='After backup' WHERE id=?")
        .bind(&f.library.id)
        .execute(&f.app.db)
        .await
        .unwrap();
    let command = |path: &Path, mode: &str| {
        std::process::Command::new(env!("CARGO_BIN_EXE_ottertrove-engine"))
            .arg("restore")
            .arg("--data-dir")
            .arg(&f.app.data)
            .arg("--backup")
            .arg(path)
            .arg(mode)
            .output()
            .unwrap()
    };
    let invalid = f._temp.path().join("invalid.sqlite3");
    fs::write(&invalid, b"invalid input").unwrap();
    assert!(command(&snapshot, "--check").status.success());
    assert!(!command(&invalid, "--check").status.success());
    assert!(
        !command(&f.app.data.join("ottertrove.sqlite3"), "--check")
            .status
            .success()
    );
    assert!(!command(&snapshot, "--desktop").status.success());

    f.app.db.close().await;
    drop(f._lock);
    assert!(!command(&invalid, "--desktop").status.success());
    let output = command(&snapshot, "--desktop");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["paused_jobs"], 1);
    assert_eq!(fs::read(&snapshot).unwrap(), original_backup);

    let recovery = sqlx::SqlitePool::connect_with(
        sqlx::sqlite::SqliteConnectOptions::new()
            .filename(report["recovery_backup"].as_str().unwrap())
            .read_only(true),
    )
    .await
    .unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT name FROM libraries")
            .fetch_one(&recovery)
            .await
            .unwrap(),
        "After backup"
    );
    recovery.close().await;

    let (restored, _lock) = db::open(&f.app.data).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT name FROM libraries")
            .fetch_one(&restored)
            .await
            .unwrap(),
        "Test"
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT status FROM jobs WHERE id=?")
            .bind(job)
            .fetch_one(&restored)
            .await
            .unwrap(),
        "needs_attention"
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM sessions")
            .fetch_one(&restored)
            .await
            .unwrap(),
        0
    );
    restored.close().await;
}
#[tokio::test]
async fn copy_and_move_preserve_exact_content_and_multi_disc_layout() {
    for mode in ["copy", "move", "hardlink"] {
        let f = Fixture::new(mode).await;
        let (plan, job, settings) = f.plan_job().await;
        organize::execute(&f.app, &job, &plan.id, &settings)
            .await
            .unwrap();
        for op in &plan.operations {
            assert!(Path::new(&op.target).exists());
            if let Some(source) = &op.source {
                assert_eq!(Path::new(source).exists(), mode != "move");
                assert_eq!(
                    Some(organize::digest(Path::new(&op.target)).unwrap()),
                    op.digest
                );
            }
        }
        assert!(plan.operations.iter().any(|op| op.target.contains("CD1")));
        assert!(plan.operations.iter().any(|op| op.target.contains("CD2")));
        assert_eq!(
            organize::load(&f.app.db, &plan.id).await.unwrap().status,
            "completed"
        );
        assert!(db::media(&f.app.db, &f.media).await.unwrap().organized);
    }
}
#[tokio::test]
async fn raced_target_is_never_overwritten_even_with_matching_contents() {
    let f = Fixture::new("move").await;
    let (plan, job, settings) = f.plan_job().await;
    let target = Path::new(&plan.operations[0].target);
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::write(target, "another user's data").unwrap();
    assert!(
        organize::execute(&f.app, &job, &plan.id, &settings)
            .await
            .is_err()
    );
    assert_eq!(fs::read_to_string(target).unwrap(), "another user's data");
    for op in &plan.operations {
        if let Some(source) = &op.source {
            assert!(Path::new(source).exists());
        }
    }
}
#[tokio::test]
async fn source_mutation_invalidates_confirmation_and_does_not_delete_source() {
    let f = Fixture::new("move").await;
    let (plan, job, settings) = f.plan_job().await;
    let source = Path::new(plan.operations[0].source.as_ref().unwrap());
    fs::write(source, "changed content").unwrap();
    assert!(organize::validate(&f.app, &plan, true).await.is_err());
    assert!(
        organize::execute(&f.app, &job, &plan.id, &settings)
            .await
            .is_err()
    );
    assert!(source.exists());
}
#[tokio::test]
async fn recover_each_commit_boundary_without_overwrite_or_repeat_delete() {
    for boundary in [
        "prepared",
        "publishing-before",
        "publishing-after",
        #[cfg(unix)]
        "publishing-linked",
        "published",
        "deleting-after",
    ] {
        let f = Fixture::new("move").await;
        let (plan, job, settings) = f.plan_job().await;
        let op = &plan.operations[0];
        let target = Path::new(&op.target);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        let stage = target
            .parent()
            .unwrap()
            .join(format!(".ottertrove-{}-0.part", plan.id));
        let status = match boundary {
            "prepared" => {
                fs::copy(op.source.as_ref().unwrap(), &stage).unwrap();
                "prepared"
            }
            "publishing-before" => {
                fs::copy(op.source.as_ref().unwrap(), &stage).unwrap();
                "publishing"
            }
            #[cfg(unix)]
            "publishing-linked" => {
                fs::copy(op.source.as_ref().unwrap(), &stage).unwrap();
                fs::hard_link(&stage, target).unwrap();
                "publishing"
            }
            "publishing-after" => {
                fs::copy(op.source.as_ref().unwrap(), target).unwrap();
                "publishing"
            }
            "deleting-after" => {
                fs::copy(op.source.as_ref().unwrap(), target).unwrap();
                fs::remove_file(op.source.as_ref().unwrap()).unwrap();
                "deleting"
            }
            _ => {
                fs::copy(op.source.as_ref().unwrap(), target).unwrap();
                "published"
            }
        };
        sqlx::query("INSERT INTO operations(plan_id,position,status,digest) VALUES(?,0,?,?)")
            .bind(&plan.id)
            .bind(status)
            .bind(&op.digest)
            .execute(&f.app.db)
            .await
            .unwrap();
        organize::execute(&f.app, &job, &plan.id, &settings)
            .await
            .unwrap_or_else(|e| panic!("{boundary}: {e}"));
        assert!(!stage.exists());
        assert_eq!(
            organize::load(&f.app.db, &plan.id).await.unwrap().status,
            "completed"
        );
        for op in &plan.operations {
            assert!(Path::new(&op.target).exists());
            if let Some(source) = &op.source {
                assert!(!Path::new(source).exists());
            }
        }
    }
}
#[tokio::test]
async fn external_target_change_blocks_source_deletion() {
    let f = Fixture::new("move").await;
    let (plan, job, settings) = f.plan_job().await;
    let op = &plan.operations[0];
    let target = Path::new(&op.target);
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::write(target, "tampered").unwrap();
    sqlx::query("INSERT INTO operations(plan_id,position,status,digest) VALUES(?,0,'published',?)")
        .bind(&plan.id)
        .bind(&op.digest)
        .execute(&f.app.db)
        .await
        .unwrap();
    assert!(
        organize::execute(&f.app, &job, &plan.id, &settings)
            .await
            .is_err()
    );
    assert!(Path::new(op.source.as_ref().unwrap()).exists());
    assert_eq!(fs::read_to_string(target).unwrap(), "tampered");
}
#[tokio::test]
async fn cancellation_prevents_file_effects() {
    let f = Fixture::new("move").await;
    let (plan, job, settings) = f.plan_job().await;
    sqlx::query("UPDATE jobs SET cancel_requested=1 WHERE id=?")
        .bind(&job.id)
        .execute(&f.app.db)
        .await
        .unwrap();
    let error = organize::execute(&f.app, &job, &plan.id, &settings)
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "整理已取消，文件操作已停止。");
    for op in &plan.operations {
        assert!(!Path::new(&op.target).exists());
        if let Some(source) = &op.source {
            assert!(Path::new(source).exists());
        }
    }
}
#[tokio::test]
async fn restart_requeues_network_jobs_but_requires_review_for_file_effects() {
    let f = Fixture::new("copy").await;
    let (plan, job, _) = f.plan_job().await;
    let (scan, _) = scheduler::submit(
        &f.app,
        JobRequest::Scan {
            library_id: f.library.id.clone(),
        },
        "scan",
    )
    .await
    .unwrap();
    sqlx::query("UPDATE jobs SET status='running'")
        .execute(&f.app.db)
        .await
        .unwrap();
    scheduler::recover(&f.app).await.unwrap();
    let status: String = sqlx::query_scalar("SELECT status FROM jobs WHERE id=?")
        .bind(&job.id)
        .fetch_one(&f.app.db)
        .await
        .unwrap();
    assert_eq!(status, "needs_attention");
    let status: String = sqlx::query_scalar("SELECT status FROM jobs WHERE id=?")
        .bind(&scan)
        .fetch_one(&f.app.db)
        .await
        .unwrap();
    assert_eq!(status, "queued");
    assert_eq!(
        organize::load(&f.app.db, &plan.id).await.unwrap().status,
        "needs_attention"
    );
}
#[tokio::test]
async fn local_access_requires_a_verified_loopback_peer() {
    use axum::{
        body::Body,
        extract::ConnectInfo,
        http::{Request, StatusCode},
    };
    use std::net::SocketAddr;
    let mut f = Fixture::new("copy").await;
    f.app.desktop_token = None;
    sqlx::query("UPDATE admin SET password_hash='',allow_local=1 WHERE id=1")
        .execute(&f.app.db)
        .await
        .unwrap();
    let router = api::router(f.app.clone(), f._temp.path().into());
    for (peer, status) in [
        (Some("127.0.0.1:4321"), StatusCode::OK),
        (Some("192.0.2.5:4321"), StatusCode::UNAUTHORIZED),
        (None, StatusCode::UNAUTHORIZED),
    ] {
        let mut request = Request::builder()
            .uri("/api/v1/settings")
            .header("host", "127.0.0.1")
            .header("x-ottertrove-local", "1")
            .body(Body::empty())
            .unwrap();
        if let Some(peer) = peer {
            request
                .extensions_mut()
                .insert(ConnectInfo(peer.parse::<SocketAddr>().unwrap()));
        }
        assert_eq!(
            router.clone().oneshot(request).await.unwrap().status(),
            status
        );
    }
}
#[tokio::test]
async fn auth_and_review_conflicts_are_enforced_by_actual_http_router() {
    let f = Fixture::new("copy").await;
    let router = api::router(f.app.clone(), f._temp.path().into());
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/media")
                .header("host", "127.0.0.1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/media")
                .header("host", "evil.example")
                .header("authorization", "Bearer test-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    for (revision, expected) in [(1, StatusCode::OK), (1, StatusCode::CONFLICT)] {
        let request = Request::builder()
            .method("PUT")
            .uri(format!("/api/v1/media/{}/review", f.media))
            .header("host", "127.0.0.1")
            .header("authorization", "Bearer test-token")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({"revision":revision,"identifier":null,"fields":{"title":"Reviewed"}})
                    .to_string(),
            ))
            .unwrap();
        assert_eq!(
            router.clone().oneshot(request).await.unwrap().status(),
            expected
        );
    }
    assert_eq!(
        db::media(&f.app.db, &f.media).await.unwrap().reviewed["title"],
        "Reviewed"
    );
}
#[test]
fn identifiers_and_output_names_are_portable() {
    assert_eq!(
        scheduler::identifier(Path::new("FC2-PPV-1234567.mp4")),
        "FC2-1234567"
    );
    assert_eq!(
        scheduler::identifier(Path::new("cawb00035.mkv")),
        "CAWB-035"
    );
    assert_eq!(organize::clean_name("../CON<>:*?/"), "＿CON＿＿＿＿＿＿");
    assert_eq!(organize::clean_name("CON"), "_CON");
    let xml = organize::nfo("ABC-123", &json!({"title":"A < B & C","score":12}));
    assert!(xml.contains("A &lt; B &amp; C"));
    assert!(xml.contains("<rating>10</rating>"));
}

#[tokio::test]
async fn plan_is_invalid_after_config_revision_changes() {
    let f = Fixture::new("copy").await;
    let (plan, _, _) = f.plan_job().await;
    sqlx::query("UPDATE settings SET revision=revision+1")
        .execute(&f.app.db)
        .await
        .unwrap();
    assert!(organize::validate(&f.app, &plan, true).await.is_err());
}

#[tokio::test]
async fn worker_timeout_crash_and_oversized_frame_do_not_poison_pool() {
    let temp = tempfile::tempdir().unwrap();
    let script = temp.path().join("fake.py");
    std::fs::write(&script,r#"import sys,json,time,os
for line in sys.stdin:
 r=json.loads(line)
 if r['method']=='hang': time.sleep(60)
 elif r['method']=='crash': os._exit(7)
 elif r['method']=='huge': print('x'*5000000,flush=True)
 else: print(json.dumps({'jsonrpc':'2.0','protocol_version':2,'id':r['id'],'result':{'ok':True}}),flush=True)
"#).unwrap();
    let python = std::env::var("OTTERTROVE_TEST_PYTHON").unwrap_or_else(|_| "python".into());
    let pool = worker::Pool::new(python, script);
    for method in ["hang", "crash", "huge"] {
        assert!(
            pool.call(method, json!({}), std::time::Duration::from_millis(500))
                .await
                .is_err()
        );
        assert_eq!(
            pool.call("ping", json!({}), std::time::Duration::from_secs(5))
                .await
                .unwrap()["ok"],
            true
        );
    }
    pool.close().await;
}

#[tokio::test]
async fn media_pagination_bounds_ten_thousand_records() {
    let f = Fixture::new("copy").await;
    let mut tx = f.app.db.begin().await.unwrap();
    for index in 0..10000 {
        sqlx::query("INSERT INTO media(id,library_id,identifier,group_key) VALUES(?,?,?,?)")
            .bind(id())
            .bind(&f.library.id)
            .bind(format!("LOAD-{index:05}"))
            .bind(format!("load-{index}"))
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let response = api::router(f.app.clone(), f._temp.path().into())
        .oneshot(
            axum::http::Request::builder()
                .uri("/api/v1/media?offset=9950&limit=50&q=LOAD-")
                .header("host", "127.0.0.1")
                .header("authorization", "Bearer test-token")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let page: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(page["total"], 10000);
    assert_eq!(page["items"].as_array().unwrap().len(), 50);
}

#[tokio::test]
async fn catalog_filters_effective_values_before_pagination() {
    use ottertrove_engine::catalog::{self, CatalogQuery};
    let f = Fixture::new("copy").await;
    let second = id();
    sqlx::query(
        "INSERT INTO media(id,library_id,identifier,group_key,metadata) VALUES(?,?,'XYZ-987',?,?)",
    )
    .bind(&second)
    .bind(&f.library.id)
    .bind(id())
    .bind(json!({"title":"Literal 100%_match"}).to_string())
    .execute(&f.app.db)
    .await
    .unwrap();
    let query = CatalogQuery {
        limit: 1,
        q: "A & B".into(),
        library_id: f.library.id.clone(),
        ..Default::default()
    };
    let page = catalog::media(&f.app, &query).await.unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].media.id, f.media);
    assert_eq!(page.items[0].file_count, 3);
    assert_eq!(page.items[0].phase, "review");
    let literal = catalog::media(
        &f.app,
        &CatalogQuery {
            limit: 1,
            q: "100%_".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(literal.total, 1);
    assert_eq!(literal.items[0].media.id, second);
    sqlx::query("UPDATE media SET reviewed=? WHERE id=?")
        .bind(json!({"title":""}).to_string())
        .bind(&f.media)
        .execute(&f.app.db)
        .await
        .unwrap();
    assert_eq!(catalog::media(&f.app, &query).await.unwrap().total, 0);
    let empty = catalog::media(
        &f.app,
        &CatalogQuery {
            limit: 50,
            phase: "unscraped".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(empty.total, 1);
    assert_eq!(empty.items[0].media.id, f.media);
    assert!(
        catalog::media(
            &f.app,
            &CatalogQuery {
                limit: 201,
                ..Default::default()
            }
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn workbench_and_job_counts_respect_library_and_plan_scope() {
    use ottertrove_engine::catalog::{self, CatalogQuery};
    let f = Fixture::new("copy").await;
    let other = id();
    sqlx::query("INSERT INTO libraries(id,name,root) VALUES(?,?,?)")
        .bind(&other)
        .bind("Other")
        .bind("other-root")
        .execute(&f.app.db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO media(id,library_id,identifier,group_key,organized) VALUES(?,?,'XYZ-987',?,1)",
    )
    .bind(id())
    .bind(&other)
    .bind(id())
    .execute(&f.app.db)
    .await
    .unwrap();
    scheduler::submit(
        &f.app,
        JobRequest::Scan {
            library_id: other.clone(),
        },
        &id(),
    )
    .await
    .unwrap();
    let plan = organize::create(&f.app, &f.media).await.unwrap();
    organize::confirm(&f.app, &plan.id).await.unwrap();
    scheduler::submit(
        &f.app,
        JobRequest::Organize {
            plan_id: plan.id.clone(),
        },
        &id(),
    )
    .await
    .unwrap();
    scheduler::submit(
        &f.app,
        JobRequest::Scrape {
            media_ids: vec![f.media.clone()],
        },
        &id(),
    )
    .await
    .unwrap();
    let scope = CatalogQuery {
        limit: 50,
        library_id: f.library.id.clone(),
        ..Default::default()
    };
    let summary = catalog::summary(&f.app, &scope).await.unwrap();
    assert_eq!(summary["total"], 1);
    assert_eq!(summary["media_counts"]["review"], 1);
    assert_eq!(summary["job_counts"]["queued"], 2);
    let queue = catalog::summary(
        &f.app,
        &CatalogQuery {
            limit: 50,
            library_id: f.library.id.clone(),
            view: "queue".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(queue, json!({"job_counts":{"queued":2}}));
    assert_eq!(catalog::jobs(&f.app, &scope).await.unwrap().1, 2);
    let scoped = catalog::jobs(
        &f.app,
        &CatalogQuery {
            limit: 50,
            plan_id: plan.id,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(scoped.1, 1);
    assert_eq!(scoped.0[0].kind, "organize");
    assert_eq!(
        catalog::summary(
            &f.app,
            &CatalogQuery {
                limit: 50,
                ..Default::default()
            }
        )
        .await
        .unwrap()["total"],
        2
    );
}

#[tokio::test]
async fn journal_read_endpoint_reports_persisted_operations_without_file_effects() {
    use axum::{
        body::{Body, to_bytes},
        http::{Request, StatusCode},
    };
    let f = Fixture::new("copy").await;
    let plan = organize::create(&f.app, &f.media).await.unwrap();
    sqlx::query("INSERT INTO operations(plan_id,position,status,detail) VALUES(?,0,'prepared',?)")
        .bind(&plan.id)
        .bind(json!({"fixture":true}).to_string())
        .execute(&f.app.db)
        .await
        .unwrap();
    let router = api::router(f.app.clone(), f._temp.path().into());
    for (id, status) in [
        (&plan.id, StatusCode::OK),
        (&"missing-plan".to_owned(), StatusCode::NOT_FOUND),
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/plans/{id}/journal"))
                    .header("host", "127.0.0.1")
                    .header("authorization", "Bearer test-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), status);
        if status == StatusCode::OK {
            let data: serde_json::Value =
                serde_json::from_slice(&to_bytes(response.into_body(), 1024 * 1024).await.unwrap())
                    .unwrap();
            assert_eq!(data["operations"][0]["status"], "prepared");
            assert_eq!(data["operations"][0]["detail"]["fixture"], true);
            assert_eq!(data["live_file_check"], false);
            assert_eq!(data["restore_checks"].as_array().unwrap().len(), 0);
        }
    }
    assert_eq!(fs::read_dir(&f.output).unwrap().count(), 0);
    assert_eq!(fs::read_dir(&f.library.root).unwrap().count(), 3);
}

#[tokio::test]
async fn settings_updates_notify_other_workspaces_and_reject_stale_versions() {
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    let f = Fixture::new("copy").await;
    let router = api::router(f.app.clone(), f._temp.path().into());
    let (revision, mut settings) = db::settings(&f.app.db).await.unwrap();
    settings.retries = 1;
    settings.output.video_named_nfo = true;
    settings.output.structured_ratings = true;
    let body = json!({"revision":revision,"settings":settings}).to_string();
    for status in [StatusCode::OK, StatusCode::CONFLICT] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/settings")
                    .header("host", "127.0.0.1")
                    .header("authorization", "Bearer test-token")
                    .header("content-type", "application/json")
                    .body(Body::from(body.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), status);
    }
    let events: Vec<(String,)> =
        sqlx::query_as("SELECT data FROM events WHERE kind='settings.updated'")
            .fetch_all(&f.app.db)
            .await
            .unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&events[0].0).unwrap(),
        json!({"revision":revision+1})
    );
    let (stored_revision, stored) = db::settings(&f.app.db).await.unwrap();
    assert_eq!(stored_revision, revision + 1);
    assert!(stored.output.video_named_nfo && stored.output.structured_ratings);
    assert!(!stored.output.identifier_in_title);
}

#[tokio::test]
async fn cancelled_discovery_preserves_prior_file_presence() {
    let f = Fixture::new("copy").await;
    let first = Path::new(&f.library.root).join("ABC-123-CD1.mkv");
    fs::remove_file(&first).unwrap();
    let (key, _) = scheduler::submit(
        &f.app,
        JobRequest::Scan {
            library_id: f.library.id.clone(),
        },
        &id(),
    )
    .await
    .unwrap();
    sqlx::query("UPDATE jobs SET cancel_requested=1 WHERE id=?")
        .bind(&key)
        .execute(&f.app.db)
        .await
        .unwrap();
    let job: Job = sqlx::query_as("SELECT * FROM jobs WHERE id=?")
        .bind(&key)
        .fetch_one(&f.app.db)
        .await
        .unwrap();
    let out = ottertrove_engine::scan::execute(
        &f.app,
        &job,
        &f.library.id,
        &db::settings(&f.app.db).await.unwrap().1,
    )
    .await
    .unwrap();
    assert_eq!(out["cancelled"], true);
    let missing: i64 = sqlx::query_scalar("SELECT count(*) FROM files WHERE presence='missing'")
        .fetch_one(&f.app.db)
        .await
        .unwrap();
    assert_eq!(missing, 0);
    let end: String =
        sqlx::query_scalar("SELECT status FROM steps WHERE job_id=? AND name='scan:discover'")
            .bind(&key)
            .fetch_one(&f.app.db)
            .await
            .unwrap();
    assert_eq!(end, "cancelled");
}

#[tokio::test]
async fn recovery_never_adopts_an_unrelated_target_with_identical_bytes() {
    let f = Fixture::new("move").await;
    let (plan, job, settings) = f.plan_job().await;
    let op = &plan.operations[0];
    let target = Path::new(&op.target);
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    let stage = target
        .parent()
        .unwrap()
        .join(format!(".ottertrove-{}-0.part", plan.id));
    let source = Path::new(op.source.as_ref().unwrap());
    fs::copy(source, &stage).unwrap();
    fs::copy(source, target).unwrap();
    sqlx::query(
        "INSERT INTO operations(plan_id,position,status,digest) VALUES(?,0,'publishing',?)",
    )
    .bind(&plan.id)
    .bind(&op.digest)
    .execute(&f.app.db)
    .await
    .unwrap();
    assert!(
        organize::execute(&f.app, &job, &plan.id, &settings)
            .await
            .is_err()
    );
    assert!(target.exists() && source.exists() && stage.exists());
}

#[tokio::test]
async fn source_credentials_replacement_is_scoped_and_atomic() {
    use ottertrove_engine::credentials::{clear, load, manual_cookies, save, saved_at};
    let f = Fixture::empty().await;
    let app = &f.app;
    let directory = app.data.join("secrets");
    fs::create_dir_all(&directory).unwrap();
    let path = directory.join("javdb.json");
    fs::write(
        &path,
        br#"{"cookies":{"_jdb_session":"old","cf_clearance":"blocked-fixture"}}"#,
    )
    .unwrap();
    assert!(load(app, "javdb").is_err());
    let mut records = manual_cookies(
        "javdb",
        [("_jdb_session".into(), "initial-fixture".into())].into(),
    )
    .unwrap();
    save(app, "javdb", &records, true).unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].domain, "javdb.com");
    assert!(records[0].host_only && records[0].secure);
    let original = fs::read(&path).unwrap();
    records[0].expires = Some(1);
    assert!(save(app, "javdb", &records, true).is_err());
    assert_eq!(fs::read(&path).unwrap(), original);
    records[0].expires = None;
    records[0].domain = "cdn.javdb.com".into();
    assert!(save(app, "javdb", &records, true).is_err());
    records[0].domain = "javdb.com".into();
    records[0].value = "replacement-fixture".into();
    save(app, "javdb", &records, true).unwrap();
    let file = fs::read_to_string(&path).unwrap();
    #[cfg(windows)]
    assert!(file.contains("dpapi") && !file.contains("replacement-fixture"));
    #[cfg(not(windows))]
    assert!(file.contains("records"));
    assert!(saved_at(app, "javdb").is_some());
    assert_eq!(
        load(app, "javdb").unwrap().unwrap()[0].value,
        "replacement-fixture"
    );
    let challenge =
        manual_cookies("javdb", [("cf_clearance".into(), "test".into())].into()).unwrap();
    assert!(save(app, "javdb", &challenge, true).is_err());
    assert!(save(app, "javdb", &challenge, false).is_err());
    assert!(save(app, "javdbapi", &records, true).is_err());
    assert!(!directory.join("javdbapi.json").exists());
    clear(app, "javdb").unwrap();
    assert!(load(app, "javdb").unwrap().is_none());
}
