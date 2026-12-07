use hearth_core::{Version, launch::arguments};
use std::collections::BTreeMap;
#[test]
fn era_argument_layouts() {
    let fixtures = [
        include_str!("fixtures/b1.7.3.json"),
        include_str!("fixtures/1.8.9.json"),
        include_str!("fixtures/1.12.2.json"),
        include_str!("fixtures/1.16.5.json"),
        include_str!("fixtures/1.21.11.json"),
        include_str!("fixtures/26.3.json"),
    ];
    for fixture in fixtures {
        let v: Version = serde_json::from_str(fixture).unwrap();
        assert!(v.downloads.contains_key("client"));
        if let Some(a) = v.arguments {
            let vars = BTreeMap::from([
                ("auth_player_name".into(), "FixtureUser".into()),
                ("game_directory".into(), "C:/Path With Spaces".into()),
            ]);
            let expanded = arguments(&a.game, &vars).unwrap();
            assert!(!expanded.contains(&"--demo".into()));
            assert!(expanded.contains(&"C:/Path With Spaces".into()));
        } else {
            assert!(v.minecraft_arguments.unwrap().contains("${auth_session}"));
        }
    }
}
#[test]
fn year_based_java_is_not_inferred() {
    let v: Version = serde_json::from_str(include_str!("fixtures/26.3.json")).unwrap();
    assert_eq!(v.java_version.unwrap().major_version, 25);
}
