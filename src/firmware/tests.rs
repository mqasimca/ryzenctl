use super::*;

const OTHER: &str = r#"[{
 "board":"Example","versions":["A","B"],
 "blocks":{"Tuning":{"guid":"11111111-2222-3333-4444-555555555555","size":20,
 "fields":[{"section":"memory","label":"Speed","width":2,"offset":1},
 {"section":"pbo","label":"Mode","width":1,"offset":0,"labels":{"2":"On"}}],
 "curve":{"mode_offset":0,"per_core":2,"sign_offset":4,"magnitude_offset":10,"capacity":4}}}}
]"#;

#[test]
fn alternate_layout() -> Result<(), Box<dyn std::error::Error>> {
    let profile = profile::select(OTHER, "Example", "B")?;
    let mut bytes = vec![0; 20];
    bytes[0] = 2;
    bytes[1..3].copy_from_slice(&6400u16.to_le_bytes());
    bytes[4] = 1;
    bytes[6] = 9;
    bytes[10] = 25;
    bytes[12] = 15;
    let settings = decode::decode(&profile, "B", Some(3), None, |name, _| {
        assert_eq!(name, "Tuning");
        Ok(bytes.clone())
    })?;
    let out = serde_json::to_value(settings)?;
    assert_eq!(out["memory"]["Speed"], 6400);
    assert_eq!(out["pbo"]["Mode"], "On");
    assert_eq!(out["curve"]["0"], -25);
    assert_eq!(out["curve"]["1"], 15);
    assert_eq!(out["curve"]["2"], "unmapped sign 9");
    assert!(out["curve"].get("3").is_none());
    assert!(out.get("devices").is_none());
    Ok(())
}

#[test]
fn topology_and_limits() -> Result<(), Error> {
    let cpu = "physical id : 0\ncpu cores : 8\n";
    assert_eq!(physical_cores(&cpu.repeat(2)), Some(8));
    assert_eq!(physical_cores(&format!("{cpu}physical id : 1")), None);
    assert_eq!(physical_cores(""), None);
    let p = profile::select(OTHER, "Example", "A")?;
    for count in [None, Some(0), Some(5)] {
        assert!(matches!(
            decode::decode(&p, "A", count, None, |_, _| Ok(vec![2; 20])),
            Err(Error::Topology)
        ));
    }
    let inactive = decode::decode(&p, "A", None, Some(Section::Curve), |_, _| Ok(vec![0; 20]))?;
    assert!(inactive.sections[&Section::Curve].is_empty());
    Ok(())
}

#[test]
fn reject_unknown_and_malformed_profiles() {
    assert!(profile::select(OTHER, "Unknown", "A").is_err());
    assert!(profile::select(OTHER, "Example", "C").is_err());
    for (from, to) in [
        ("Tuning", "../Tuning"),
        ("Speed", r"Speed\nLabel"),
        (r#""size":20"#, r#""structure":"bad/name","size":20"#),
        (r#""size":20"#, r#""structure":"","size":20"#),
        (r#""2":"On""#, r#""300":"On""#),
        (r#""2":"On""#, r#""2":" ""#),
        (r#""magnitude_offset":10"#, r#""magnitude_offset":5"#),
        (r#""mode_offset":0"#, r#""mode_offset":6"#),
        ("11111111", "bad"),
        ("20,", "12,"),
        ("[\"A\",\"B\"]", "[\"A\",\"A\"]"),
        ("\"offset\":1", "\"offset\":18446744073709551615"),
        ("\"width\":2", "\"width\":3"),
        ("\"capacity\":4", "\"capacity\":10000"),
    ] {
        assert!(
            profile::select(&OTHER.replace(from, to), "Example", "A").is_err(),
            "{to}"
        );
    }
}

#[test]
fn exact_payload_size_and_attributes() -> Result<(), Error> {
    let read = |v: &[u8]| payload(v, "test", 2, Path::new("fixture"));
    assert_eq!(read(&[7, 0, 0, 0, 18, 34])?, [18, 34]);
    for size in [0, 3, 4, 5, 7, 100] {
        assert!(matches!(read(&vec![0; size]), Err(Error::Size { .. })));
    }
    Ok(())
}

#[test]
fn catalog_integrity() -> Result<(), Error> {
    let catalog: Vec<Profile> = serde_json::from_str(CATALOG)?;
    assert!(!catalog.is_empty());
    for p in catalog {
        for version in p.versions {
            let profile = profile::select(CATALOG, &p.board, &version)?;
            assert!(!profile.blocks.contains_key("AMITSESetup"));
            decode::decode(&profile, &version, None, None, |_, b| Ok(vec![0; b.size]))?;
        }
    }
    Ok(())
}

#[test]
fn baseline_validation() -> Result<(), Error> {
    let fixture = || Baseline {
        board: "Example".into(),
        version: "B".into(),
        blocks: BTreeMap::from([(
            "Tuning".into(),
            Fingerprint {
                sha256: "a".repeat(64),
            },
        )]),
    };
    let baseline = fixture();
    let mut other = fixture();
    assert_eq!(baseline.compare(&other)?["Tuning"], Comparison::Match);
    let set = |b: &mut Baseline, s: &str| {
        b.blocks.insert(
            "Tuning".into(),
            Fingerprint {
                sha256: s.repeat(64),
            },
        );
    };
    set(&mut other, "b");
    assert_eq!(baseline.compare(&other)?["Tuning"], Comparison::Changed);
    set(&mut other, "g");
    assert!(baseline.compare(&other).is_err());
    other.blocks.clear();
    assert!(baseline.compare(&other).is_err());
    Ok(())
}

#[test]
fn offline_structure_requires_one_block_name() -> Result<(), Box<dyn std::error::Error>> {
    let mut catalog: serde_json::Value = serde_json::from_str(OTHER)?;
    let blocks = &mut catalog[0]["blocks"];
    blocks["Tuning"]["structure"] = serde_json::json!("TYPE");
    blocks["Other"] = serde_json::json!({"structure":"TYPE","guid":"11111111-2222-3333-4444-555555555555","size":2});
    assert!(profile::validated(&catalog.to_string()).is_err());
    Ok(())
}
