use super::*;

fn map_of(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (String::from(*k), String::from(*v)))
        .collect()
}

#[test]
fn test_jj_repo_working_copy_auto_snapshot_stable_change_id_and_op_log_restore() {
    let files = map_of(&[
        (
            "main.tona",
            "bpm: 128\nimport \"tracks/02_bass.tona\" as bass\n",
        ),
        (
            "tracks/02_bass.tona",
            "let sub = PolySynth { cutoff: 300.hz }\nsub > out;\n",
        ),
    ]);
    let cas = map_of(&[("samples/amen.flac", "e3b0c44298fc1c149afbf4c8996fb924")]);
    let mut repo = TonaJjRepo::new(
        String::from("p1"),
        String::from("Alice"),
        files,
        cas.clone(),
        100,
    );
    let init_chg = repo.wc_change_id.clone();
    assert!(init_chg.as_str().starts_with("kpqxy"));
    let c1 = repo.snapshot_working_copy(
        "tracks/02_bass.tona",
        String::from("let sub = PolySynth { cutoff: 450.hz }\n"),
        "450",
        110,
    );
    let c2 = repo.snapshot_working_copy(
        "tracks/02_bass.tona",
        String::from("let sub = PolySynth { cutoff: 650.hz }\n"),
        "650",
        120,
    );
    let c3 = repo.snapshot_working_copy(
        "tracks/02_bass.tona",
        String::from("let sub = PolySynth { cutoff: 900.hz }\n"),
        "900",
        130,
    );
    assert_eq!(repo.wc_change_id, init_chg);
    assert_ne!(c1, c2);
    assert_ne!(c2, c3);
    assert!(repo.undo_operation() && repo.wc_commit_id == c2);
    let (new_chg, c4) = repo.jj_new("variation", 140);
    assert!(new_chg != init_chg && c4 != c3 && repo.restore_operation(1));
    assert_eq!(repo.wc_commit_id, c1);
    assert_eq!(
        repo.working_copy_commit().map(|c| &c.tree.sample_cas_refs),
        Some(&cas)
    );
}

#[test]
fn test_jj_three_way_merge_disjoint_ast_auto_resolves_and_overlapping_creates_playable_algebraic_conflict()
 {
    let base_s = "sub = PolySynth(cutoff: 300hz, res: 0.25)\nsub > out\n#drop 4bars {\n    sub [C2:1bar C2:1bar Eb2:1bar G2:1bar]\n}\n";
    let files = map_of(&[
        (
            "main.tona",
            "bpm: 128\nuse \"tracks/02_bass.tona\" as bass\n",
        ),
        ("tracks/02_bass.tona", base_s),
    ]);
    let mut repo = TonaJjRepo::new(
        String::from("p1"),
        String::from("Alice"),
        files,
        BTreeMap::new(),
        100,
    );
    let base_id = repo.wc_commit_id.clone();
    let (_, side_a_cid) = repo.jj_new("Side A", 110);
    assert_ne!(side_a_cid.0, "");
    let sa_id = repo.snapshot_working_copy(
        "tracks/02_bass.tona",
        base_s.replace("300hz", "520hz"),
        "cutoff",
        115,
    );
    assert!(repo.restore_operation(0));
    let (_, side_b_cid) = repo.jj_new("Side B", 120);
    assert_ne!(side_b_cid.0, "");
    let sb_s = base_s.replace("0.25", "0.70").replace(
        "sub [C2:1bar C2:1bar Eb2:1bar G2:1bar]",
        "sub [F2:1bar F2:1bar Ab2:1bar C3:1bar]",
    );
    let sb_id = repo.snapshot_working_copy("tracks/02_bass.tona", sb_s, "res+notes", 125);
    let disjoint_merge_id = repo
        .merge_commits(&base_id, &sa_id, &sb_id, 130)
        .expect("Disjoint merge");
    assert_ne!(disjoint_merge_id.0, "");
    let merged = repo.get_file_merge("tracks/02_bass.tona").expect("Merged");
    assert!(
        merged.is_resolved()
            && merged.active_value().contains("520hz")
            && merged.active_value().contains("0.7")
            && merged.active_value().contains("F2")
    );

    assert!(repo.restore_operation(0));
    let (_, conf_a_cid) = repo.jj_new("Conf A", 200);
    assert_ne!(conf_a_cid.0, "");
    let ca_id = repo.snapshot_working_copy(
        "tracks/02_bass.tona",
        base_s.replace("300hz", "400hz"),
        "400",
        210,
    );
    assert!(repo.restore_operation(0));
    let (_, conf_b_cid) = repo.jj_new("Conf B", 220);
    assert_ne!(conf_b_cid.0, "");
    let cb_id = repo.snapshot_working_copy(
        "tracks/02_bass.tona",
        base_s.replace("300hz", "1600hz"),
        "1600",
        230,
    );
    let conf_id = repo
        .merge_commits(&base_id, &ca_id, &cb_id, 240)
        .expect("Conflict merge");
    let c_state = repo
        .get_file_merge("tracks/02_bass.tona")
        .expect("Conflicted");
    assert!(
        c_state.is_conflicted()
            && !c_state.active_value().contains("<<<<<<<")
            && repo.compile_working_copy().graph.is_some()
    );
    let (_, desc_id) = repo.jj_new("Descendant", 245);
    repo.wc_commit_id = conf_id;
    let res_id = repo
        .resolve_conflict_choose_side("tracks/02_bass.tona", 1, 250)
        .expect("Resolve");
    assert!(
        repo.get_file_merge("tracks/02_bass.tona")
            .unwrap()
            .active_value()
            .contains("1600hz")
            && repo.commits[&desc_id].parent_ids.contains(&res_id)
    );
}

#[test]
fn test_deep_link_parse_and_fork_lineage_zero_sample_duplication() {
    let uri = "tona://s/live8f4a2c1e?rev=kpqxywonmtvr&track=02_bass&bar=17.1&mode=fork";
    let link = TonaDeepLink::parse(uri).expect("Parse deep link");
    assert_eq!(
        TonaDeepLink::parse(&link.to_uri()).expect("Roundtrip"),
        link
    );
    let embed_uri = "https://studio.tona.internal:3000/studio?embed=1&s=live8f4a2c1e";
    assert_eq!(
        TonaDeepLink::parse(embed_uri).unwrap().mode,
        DeepLinkMode::Embed
    );
    let files = map_of(&[(
        "tracks/02_bass.tona",
        "let sub = PolySynth { cutoff: 400.hz }\n",
    )]);
    let cas = map_of(&[("samples/vox.flac", "a1b2c3d4e5f6")]);
    let up = TonaJjRepo::new(
        String::from("p1"),
        String::from("Alice"),
        files,
        cas.clone(),
        50,
    );
    let mut forked = up.fork_project("p2", "Bob", &link.session_hash, 60);
    assert_eq!(
        forked
            .working_copy_commit()
            .map(|c| &c.tree.sample_cas_refs),
        Some(&cas)
    );
    let fork_edit_cid = forked.snapshot_working_copy(
        "tracks/02_bass.tona",
        String::from("let sub = PolySynth { cutoff: 920.hz }\n"),
        "Acid",
        65,
    );
    assert_ne!(fork_edit_cid.0, "");
    let prop = forked.create_remix_proposal("Acid 303");
    assert_eq!(prop.target_commit_id, up.wc_commit_id);
    assert_eq!(
        prop.modified_files,
        vec![String::from("tracks/02_bass.tona")]
    );
}
