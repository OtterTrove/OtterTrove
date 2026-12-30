use super::*;
use serde_json::json;
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    thread,
};

const FIXTURE: &[u8] = b"OtterTrove offline updater fixture";
// Public test vector only. The temporary test signing key is discarded.
const KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDlFQkZCRUQwOEMzMkY5RDIKUldUUytUS00wTDYvbmpSeHg1b1BGcTNhMHhlL2piTm12cjc0WUdVU1lGanllWGM5MFF3bG96emQK";
const SIGNATURE: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVUUytUS00wTDYvbnMwTWZVK3F6TExtWWxLd2tZclFENDRYZDVBQ2NvTDZOU1hHZktvQ1dWSjZtdzNKVXNlQVJjK0gwMm1Wclp1ZWs2c1AzR1paOXJSd3JaODhneUdNOVFrPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk3OTY4ODc0CWZpbGU6dGVzdC1wYXlsb2FkCXZlcnNpb246MC4xLjAtYmV0YTEwCm0wUGNuaStsMlJicHhIVm04cEIzOFk1Z2R3U0RWaTZ4bHJUVTdreUtHTWZlV1c2c0FpQ0sxdUh0cXQzWUhGaU9pamI4ekZkbW1qZEE4UmFsYVNTWUNRPT0K";

fn release(tag: &str, pre: bool, asset_state: &str) -> GithubRelease {
    let installer = format!("OtterTrove_{}_x64-setup.exe", &tag[1..]);
    let assets = ["latest.json", &installer, &format!("{installer}.sig")]
        .map(|name| json!({"name":name,"state":asset_state,"size":1}));
    serde_json::from_value(json!({
        "tag_name": tag,
        "draft": false,
        "prerelease": pre,
        "assets": assets
    }))
    .unwrap()
}

#[test]
fn github_beta_feed_selects_the_newest_complete_release() {
    let current = "0.1.0-beta2".parse().unwrap();
    let mut draft = release("v0.2.0", false, "uploaded");
    draft.draft = true;
    let selected = candidate(
        &current,
        vec![
            release("v0.1.0-beta9", true, "uploaded"),
            release("v0.1.0-beta10", true, "uploaded"),
            release("v0.1.0-beta11", true, "starter"),
            draft,
        ],
    )
    .unwrap();
    assert_eq!(selected.version.to_string(), "0.1.0-beta10");
    assert_eq!(
        selected.manifest.as_str(),
        "https://github.com/OtterTrove/OtterTrove/releases/download/v0.1.0-beta10/latest.json",
    );
    assert!(
        candidate(
            &"0.1.0".parse().unwrap(),
            vec![
                release("v0.1.1-beta1", true, "uploaded"),
                release("v0.1.2-beta1", false, "uploaded")
            ],
        )
        .is_none()
    );
}

fn download(
    current: &str,
    version: &str,
    key: &str,
    signature: &str,
    installer: Vec<u8>,
) -> tauri_plugin_updater::Result<Vec<u8>> {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let url = format!("{base}/setup.exe");
    let manifest_url = format!("{base}/latest.json");
    let manifest = serde_json::to_vec(&json!({
        "version": version,
        "platforms": {
            "windows-x86_64": {"url": url, "signature": signature},
        }
    }))
    .unwrap();
    let server = thread::spawn(move || {
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        for (bytes, path) in [(&manifest, "/latest.json"), (&installer, "/setup.exe")] {
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(
                            std::time::Instant::now() < deadline,
                            "missing download request"
                        );
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(e) => panic!("{e}"),
                }
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            stream
                .set_write_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert!(line.starts_with(&format!("GET {path} ")), "{line}");
            loop {
                line.clear();
                if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
            }
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                bytes.len()
            )
            .unwrap();
            stream.write_all(bytes).unwrap();
        }
    });
    let mut context = tauri::test::mock_context(tauri::test::noop_assets());
    context.package_info_mut().version = current.parse().unwrap();
    context.config_mut().plugins.0.insert(
        "updater".into(),
        json!({
            "pubkey": key,
            "endpoints": [],
            "dangerousInsecureTransportProtocol": true,
            "requireSignedVersion": true
        }),
    );
    let app = tauri::test::mock_builder()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .build(context)
        .unwrap();
    let selected = Candidate {
        version: version.parse().unwrap(),
        manifest: manifest_url.parse().unwrap(),
        installer: url.parse().unwrap(),
    };
    let downloaded = tauri::async_runtime::block_on(async {
        let update = check_candidate(app.handle(), selected).await.unwrap();
        update.download(|_, _| {}, || {}).await
    });
    server.join().unwrap();
    downloaded
}

#[test]
fn tauri_verifies_downloaded_bytes_and_signed_beta_version() {
    assert_eq!(
        download(
            "0.1.0-beta2",
            "0.1.0-beta10",
            KEY,
            SIGNATURE,
            FIXTURE.to_vec()
        )
        .unwrap(),
        FIXTURE,
    );
    assert!(matches!(
        download(
            "0.1.0-beta2",
            "0.1.0-beta10",
            KEY,
            SIGNATURE,
            b"tampered".to_vec()
        ),
        Err(tauri_plugin_updater::Error::Minisign(_))
    ));
    assert!(matches!(
        download(
            "0.1.0-beta2",
            "0.1.0-beta11",
            KEY,
            SIGNATURE,
            FIXTURE.to_vec()
        ),
        Err(tauri_plugin_updater::Error::SignedVersionMismatch { .. })
    ));
}

#[test]
#[ignore = "uses the release manifest, installer and public key provided locally"]
fn tauri_verifies_a_published_installer_offline() {
    let fixture = std::path::PathBuf::from(std::env::var_os("OTTERTROVE_TEST_RELEASE").unwrap());
    let key = std::fs::read_to_string(fixture.join("tauri-key.pub")).unwrap();
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fixture.join("latest.json")).unwrap()).unwrap();
    let version = manifest["version"].as_str().unwrap();
    let signature = manifest["platforms"]["windows-x86_64"]["signature"]
        .as_str()
        .unwrap();
    let bytes = std::fs::read(fixture.join(format!("OtterTrove_{version}_x64-setup.exe"))).unwrap();
    assert!(
        download("0.1.0-beta0", version, key.trim(), signature, bytes.clone()).unwrap() == bytes
    );
    let mut tampered = bytes;
    tampered[0] ^= 1;
    assert!(matches!(
        download("0.1.0-beta0", version, key.trim(), signature, tampered),
        Err(tauri_plugin_updater::Error::Minisign(_))
    ));
}
