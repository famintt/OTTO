//! Tests production logic directly, without Tauri or external core assets.
// Parser, config, and persistence regressions share the production modules below.
#![allow(dead_code)]

#[path = "../src-tauri/src/lifecycle.rs"]
pub mod lifecycle;
#[path = "../src-tauri/src/model.rs"]
pub mod model;
#[path = "../src-tauri/src/proxy.rs"]
pub mod proxy;
#[path = "../src-tauri/src/storage.rs"]
pub mod storage;
#[path = "../src-tauri/src/tun.rs"]
pub mod tun;
// Windows gets the same policy through the real sysproxy adapter below.
#[cfg(not(windows))]
#[path = "../src-tauri/src/sysproxy_policy.rs"]
pub mod sysproxy_policy;
// Compile the real platform adapter; its tests use only the in-memory backend.
#[cfg(windows)]
#[path = "../src-tauri/src/sysproxy.rs"]
pub mod sysproxy;

#[cfg(test)]
mod workflow_syntax {
    #[test]
    fn github_workflows_are_valid_yaml() {
        for (name, text) in [
            ("quality", include_str!("../.github/workflows/quality.yml")),
            ("windows", include_str!("../.github/workflows/release.yml")),
            (
                "macos",
                include_str!("../.github/workflows/release-macos.yml"),
            ),
            (
                "android",
                include_str!("../.github/workflows/release-android.yml"),
            ),
        ] {
            let document: serde_yaml::Value =
                serde_yaml::from_str(text).unwrap_or_else(|error| panic!("{name}: {error}"));
            assert!(document.get("on").is_some(), "{name}: missing trigger");
            assert!(
                document
                    .get("jobs")
                    .and_then(serde_yaml::Value::as_mapping)
                    .is_some(),
                "{name}: missing jobs"
            );
        }
    }
}

#[cfg(test)]
mod node_preselection {
    use super::{
        model::{Profile, Settings},
        proxy, storage,
    };

    fn profile(id: i64) -> Profile {
        serde_json::from_value(serde_json::json!({
            "id":id,"name":"mixed","kind":"remote","url":null,"node_count":3,"updated_at":1,
            "nodes":["ss://aes-128-gcm:password@example.com:8388#DIRECT", "vless://uuid@example.com:443#Otter"],
            "clash_yaml":"proxies:\n  - {name: DIRECT, type: trojan, server: clash.example.com, port: 443, password: pw}\n",
            "otter_links":["otter://first", " otter://first ", "otter://second"]
        })).unwrap()
    }

    fn settings(id: i64) -> Settings {
        Settings {
            active_profile: id,
            ctl_secret: "0123456789abcdef0123456789abcdef".into(),
            ..Settings::default()
        }
    }

    #[test]
    fn stopped_mixed_preview_uses_exact_start_names_and_saved_member() {
        let profile = profile(7);
        let initial = settings(7);
        let preview = proxy::preview_nodes(&initial, &profile).unwrap();
        let names: Vec<_> = preview.iter().map(|node| node.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "自动选择",
                "DIRECT 2",
                "Otter",
                "DIRECT 3",
                "Otter 2",
                "Otter 2 2",
                "DIRECT"
            ]
        );
        assert!(preview.iter().all(|node| node.selectable));
        let candidate =
            proxy::selection_candidate(&initial, &[profile.clone()], "节点选择", "Otter 2")
                .unwrap();
        let saved = storage::next_settings(&initial, candidate).unwrap();
        let preview = proxy::preview_nodes(&saved, &profile).unwrap();
        assert_eq!(
            preview
                .iter()
                .filter(|node| node.selected)
                .map(|node| node.name.as_str())
                .collect::<Vec<_>>(),
            ["Otter 2"]
        );
        let (nodes, clash, _) = proxy::profile_inputs(&profile).unwrap();
        // Actual Otter ports differ from preview placeholders, but member identity cannot differ.
        let text = proxy::build_config_checked(
            &saved,
            &nodes,
            &clash,
            &[("Otter".into(), 17800), ("Otter 2".into(), 17801)],
            None,
        )
        .unwrap();
        let config: serde_yaml::Value = serde_yaml::from_str(&text).unwrap();
        let actual: Vec<_> = config["proxy-groups"][1]["proxies"]
            .as_sequence()
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap())
            .collect();
        assert_eq!(
            preview
                .iter()
                .map(|node| node.name.as_str())
                .collect::<Vec<_>>(),
            actual
        );
        assert_eq!(actual[0], "Otter 2");
        assert_eq!(config["profile"]["store-selected"].as_bool(), Some(false));
    }

    #[test]
    fn choice_roundtrips_atomic_document_and_survives_app_restart_without_a_core() {
        let root = std::env::temp_dir().join(format!(
            "otto-preselection-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let profile = profile(7);
        let initial = settings(7);
        let candidate =
            proxy::selection_candidate(&initial, &[profile.clone()], "节点选择", "DIRECT 3")
                .unwrap();
        let saved = storage::next_settings(&initial, candidate).unwrap();
        let document = storage::Document {
            schema_version: storage::SCHEMA_VERSION,
            settings: saved.clone(),
            profiles: vec![profile],
        };
        storage::atomic_write_json(&root.join(storage::DOCUMENT_NAME), &document).unwrap();
        let reopened = storage::load(&root).unwrap();
        assert_eq!(reopened.settings.revision, saved.revision);
        assert_eq!(
            reopened
                .settings
                .proxy_selections
                .get(&7)
                .map(String::as_str),
            Some("DIRECT 3")
        );
        let preview = proxy::preview_nodes(&reopened.settings, &reopened.profiles[0]).unwrap();
        assert_eq!(preview[0].name, "DIRECT 3");
        assert!(preview[0].selected);
        let (nodes, clash, links) = proxy::profile_inputs(&reopened.profiles[0]).unwrap();
        let text = proxy::build_config_checked(
            &reopened.settings,
            &nodes,
            &clash,
            &proxy::preview_otter(&links),
            None,
        )
        .unwrap();
        let config: serde_yaml::Value = serde_yaml::from_str(&text).unwrap();
        assert_eq!(
            config["proxy-groups"][1]["proxies"][0].as_str(),
            Some("DIRECT 3")
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn provider_only_subscriptions_and_saved_profiles_have_actionable_errors() {
        let yaml = "proxy-providers:\n  airport:\n    type: http\n    url: https://example.invalid/sub?token=hidden\n    path: ./provider.yaml\nproxy-groups:\n  - { name: 节点选择, type: select, use: [airport] }\n";
        for body in [yaml.to_string(), proxy::b64_encode(yaml.as_bytes())] {
            assert!(proxy::clash_proxies(&body).is_empty());
            let hint = proxy::empty_subscription_hint(&body);
            assert!(
                hint.contains("proxy-providers")
                    && hint.contains("内核加载 provider")
                    && hint.contains("内联 proxies")
            );
            assert!(!hint.contains("hidden"));
            let mut old = profile(7);
            old.nodes.clear();
            old.otter_links.clear();
            old.clash_yaml = Some(body);
            assert_eq!(proxy::preview_nodes(&settings(7), &old).unwrap_err(), hint);
        }
        assert!(
            proxy::empty_subscription_hint(r#"{"outbounds":[{"type":"selector"}]}"#)
                .contains("sing-box")
        );
        assert!(!proxy::empty_subscription_hint("not-a-subscription").contains("proxy-providers"));
    }

    #[test]
    fn selection_is_per_profile_and_rejects_stale_members_or_automatic_groups() {
        let profiles = vec![profile(7), profile(8)];
        let initial = settings(7);
        assert!(proxy::selection_candidate(&initial, &profiles, "自动选择", "DIRECT 2").is_err());
        assert!(
            proxy::selection_candidate(&initial, &profiles, "节点选择", "removed-node").is_err()
        );
        assert!(proxy::selection_candidate(&settings(0), &profiles, "节点选择", "DIRECT").is_err());
        let chosen =
            proxy::selection_candidate(&initial, &profiles, "节点选择", "DIRECT 3").unwrap();
        let mut switched = chosen.clone();
        switched.active_profile = 8;
        let other = proxy::preview_nodes(&switched, &profiles[1]).unwrap();
        assert_eq!(other[0].name, "自动选择");
        let stale = Settings {
            proxy_selections: [(7, "removed-node".into())].into(),
            ..initial
        };
        let preview = proxy::preview_nodes(&stale, &profiles[0]).unwrap();
        assert_eq!(preview[0].name, "自动选择");
        assert_eq!(preview.iter().filter(|node| node.selected).count(), 1);
        let legacy: Settings =
            serde_json::from_value(serde_json::json!({"active_profile":7})).unwrap();
        assert!(legacy.proxy_selections.is_empty());
    }
}
