use tonband::sfz::SfzParser;

#[test]
fn test_parse_simple_region() {
    let sfz_text = r"
<region>
sample=snare.wav
lokey=36
hikey=48
lovel=10
hivel=120
pitch_keycenter=40
";
    let regions = SfzParser::parse(sfz_text);
    assert_eq!(regions.len(), 1);
    let region = &regions[0];
    assert_eq!(region.sample, "snare.wav");
    assert_eq!(region.lokey, 36);
    assert_eq!(region.hikey, 48);
    assert_eq!(region.lovel, 10);
    assert_eq!(region.hivel, 120);
    assert_eq!(region.pitch_keycenter, 40);
}

#[test]
fn test_parse_multiple_regions() {
    let sfz_text = r"
<region> sample=kick.wav key=36
<region> sample=snare.wav key=38
";
    let regions = SfzParser::parse(sfz_text);
    assert_eq!(regions.len(), 2);
    assert_eq!(regions[0].sample, "kick.wav");
    assert_eq!(regions[0].lokey, 36);
    assert_eq!(regions[0].hikey, 36);

    assert_eq!(regions[1].sample, "snare.wav");
    assert_eq!(regions[1].lokey, 38);
    assert_eq!(regions[1].hikey, 38);
}

#[test]
fn test_parse_comments_and_whitespace() {
    let sfz_text = r"
// This is a comment
<region>
sample=snare.wav

// Another comment
  lokey=36  
";
    let regions = SfzParser::parse(sfz_text);
    assert_eq!(regions.len(), 1);
    let region = &regions[0];
    assert_eq!(region.sample, "snare.wav");
    assert_eq!(region.lokey, 36);
}

#[test]
fn test_parse_key_shortcut() {
    let sfz_text = r"
<region> sample=snare.wav key=60
";
    let regions = SfzParser::parse(sfz_text);
    assert_eq!(regions.len(), 1);
    let region = &regions[0];
    assert_eq!(region.lokey, 60);
    assert_eq!(region.hikey, 60);
}

#[test]
fn test_parse_defaults() {
    let sfz_text = r"
<region>
";
    let regions = SfzParser::parse(sfz_text);
    assert_eq!(regions.len(), 1);
    let region = &regions[0];
    assert_eq!(region.sample, "");
    assert_eq!(region.lokey, 0);
    assert_eq!(region.hikey, 127);
    assert_eq!(region.lovel, 0);
    assert_eq!(region.hivel, 127);
    assert_eq!(region.pitch_keycenter, 60);
}

#[test]
fn test_parse_invalid_values() {
    let sfz_text = r"
<region>
lokey=invalid
hikey=100
";
    let regions = SfzParser::parse(sfz_text);
    assert_eq!(regions.len(), 1);
    let region = &regions[0];
    assert_eq!(region.lokey, 0); // Should remain default
    assert_eq!(region.hikey, 100);
}

#[test]
#[cfg(feature = "super-nodes")]
fn test_to_sample_zone() {
    use tonband::sfz::SfzRegion;
    let region = SfzRegion {
        sample: "test.wav".into(),
        lokey: 36,
        hikey: 48,
        lovel: 64,
        hivel: 127,
        pitch_keycenter: 40,
        ..Default::default()
    };
    let zone = region.to_sample_zone();
    assert_eq!(zone.note_range, (36, 48));
    assert_eq!(zone.velocity_range, (64.0 / 127.0, 127.0 / 127.0));
    assert_eq!(zone.root_note, 40);
}

#[test]
fn test_parse_ignore_content_before_region() {
    let sfz_text = r"
sample=ignored.wav
key=60
<region>
sample=snare.wav
key=36
";
    let regions = SfzParser::parse(sfz_text);
    assert_eq!(regions.len(), 1);
    let region = &regions[0];
    assert_eq!(region.sample, "snare.wav");
    assert_eq!(region.lokey, 36);
    assert_eq!(region.hikey, 36);
}

#[test]
fn test_parse_loop_points_and_offsets() {
    let sfz_text = r"
<region>
sample=snare.wav
offset=100
end=1000
loop_start=200
loop_end=800
";
    let regions = SfzParser::parse(sfz_text);
    assert_eq!(regions.len(), 1);
    let region = &regions[0];
    assert_eq!(region.sample, "snare.wav");
    assert_eq!(region.offset, Some(100));
    assert_eq!(region.end, Some(1000));
    assert_eq!(region.loop_start, Some(200));
    assert_eq!(region.loop_end, Some(800));
}

#[test]
fn test_parse_tune_and_transpose() {
    let sfz_text = r"
<region>
sample=snare.wav
tune=-50
transpose=2
";
    let regions = SfzParser::parse(sfz_text);
    assert_eq!(regions.len(), 1);
    let region = &regions[0];
    assert_eq!(region.sample, "snare.wav");
    assert_eq!(region.tune, Some(-50));
    assert_eq!(region.transpose, Some(2));
}

#[test]
fn test_parse_ampeg() {
    let sfz_text = r"
<region>
sample=snare.wav
ampeg_attack=0.1
ampeg_decay=0.2
ampeg_sustain=50
ampeg_release=0.5
";
    let regions = SfzParser::parse(sfz_text);
    assert_eq!(regions.len(), 1);
    let region = &regions[0];
    assert_eq!(region.sample, "snare.wav");
    assert_eq!(region.ampeg_attack, Some(0.1));
    assert_eq!(region.ampeg_decay, Some(0.2));
    assert_eq!(region.ampeg_sustain, Some(50.0));
    assert_eq!(region.ampeg_release, Some(0.5));
}

#[test]
fn test_parse_include() {
    let sfz_text = r#"
#include "included.sfz"
<region> sample=kick.wav key=36
"#;
    let resolver = |path: &str| {
        if path == "included.sfz" {
            Some("<region> sample=snare.wav key=38".to_string())
        } else {
            None
        }
    };
    let regions = SfzParser::parse_with_resolver(sfz_text, resolver);
    assert_eq!(regions.len(), 2);
    assert_eq!(regions[0].sample, "snare.wav");
    assert_eq!(regions[0].lokey, 38);
    assert_eq!(regions[1].sample, "kick.wav");
    assert_eq!(regions[1].lokey, 36);
}

#[test]
fn test_parse_quoted_values() {
    let sfz_text = r#"
<region> sample="snare drum.wav" key=60
<region> sample='kick drum.wav' key=36
"#;
    let regions = SfzParser::parse(sfz_text);
    assert_eq!(regions.len(), 2);
    assert_eq!(regions[0].sample, "snare drum.wav");
    assert_eq!(regions[0].lokey, 60);
    assert_eq!(regions[1].sample, "kick drum.wav");
    assert_eq!(regions[1].lokey, 36);
}

#[test]
fn test_parse_note_names() {
    let sfz_text = r"
<region> sample=kick.wav key=C4
<region> sample=snare.wav lokey=C#3 hikey=D#3
<region> sample=hihat.wav key=Bb4
";
    let regions = SfzParser::parse(sfz_text);
    assert_eq!(regions.len(), 3);

    assert_eq!(regions[0].sample, "kick.wav");
    assert_eq!(regions[0].lokey, 60);
    assert_eq!(regions[0].hikey, 60);
    assert_eq!(regions[0].pitch_keycenter, 60);

    assert_eq!(regions[1].sample, "snare.wav");
    assert_eq!(regions[1].lokey, 49);
    assert_eq!(regions[1].hikey, 51);

    assert_eq!(regions[2].sample, "hihat.wav");
    assert_eq!(regions[2].lokey, 70);
    assert_eq!(regions[2].hikey, 70);
}

#[test]
fn test_key_sets_pitch_keycenter() {
    let sfz_text = r"
<region> sample=snare.wav key=60
";
    let regions = SfzParser::parse(sfz_text);
    assert_eq!(regions.len(), 1);
    let region = &regions[0];
    assert_eq!(region.lokey, 60);
    assert_eq!(region.hikey, 60);
    assert_eq!(region.pitch_keycenter, 60);
}

#[test]
fn test_parse_control_default_path() {
    let sfz_text = r"
<control>
default_path=Samples\
<region> sample=snare.wav key=60
<control>
default_path=MoreSamples/
<region> sample=kick.wav key=36
";
    let regions = SfzParser::parse(sfz_text);
    assert_eq!(regions.len(), 2);
    let first_region = &regions[0];
    assert_eq!(first_region.sample, "Samples/snare.wav");
    let second_region = &regions[1];
    assert_eq!(second_region.sample, "MoreSamples/kick.wav");
}

#[test]
fn test_parse_long_default_path_over_200_bytes() {
    let long_dir = "Library/Multisampled/Orchestral/Vintage/Keys/GrandPiano/CloseMics/24bit_48khz/Nested/Subdir/VelocityLayers/RoundRobin/SetA/Batch01/ChannelPair/StereoSamples/";
    let file_name = "grand_piano_velocity_layer_08_c4_round_robin_04_stereo.wav";
    let sfz_text =
        format!("<control>\ndefault_path={long_dir}\n<region> sample={file_name} key=60\n");
    let regions = SfzParser::parse(&sfz_text);
    assert_eq!(regions.len(), 1);
    let expected = format!("{long_dir}{file_name}");
    assert!(
        expected.len() >= 200,
        "test fixture path should be >= 200 bytes, got {}",
        expected.len()
    );
    assert_eq!(regions[0].sample, expected);
    assert_eq!(regions[0].lokey, 60);
}

#[test]
#[cfg(feature = "super-nodes")]
fn test_to_sample_zone_tune_cents() {
    use tonband::sfz::SfzRegion;
    let region = SfzRegion {
        sample: "test.wav".into(),
        tune: Some(-50),
        transpose: Some(2),
        ..Default::default()
    };
    let zone = region.to_sample_zone();
    assert_eq!(zone.tune_cents, 150);
}

#[test]
fn test_sfz_global_direct_region_and_unquoted_spaces() {
    let sfz_text = r"
<global> volume=-6 ampeg_release=0.45 pan=-2 ampeg_sustain=50
<region> sample=my piano C4.wav lokey=60 hikey=72 pitch_keycenter=60
";
    let regions = SfzParser::parse(sfz_text);
    assert_eq!(regions.len(), 1);
    let r = &regions[0];
    assert_eq!(r.sample, "my piano C4.wav");
    assert_eq!(r.lokey, 60);
    assert_eq!(r.hikey, 72);
    assert_eq!(r.pitch_keycenter, 60);
    assert_eq!(r.volume, Some(-6.0));
    assert_eq!(r.ampeg_release, Some(0.45));
    #[cfg(feature = "super-nodes")]
    {
        let zone = r.to_sample_zone();
        assert!(
            (zone.pan - (-0.02)).abs() < 1e-5,
            "SFZ pan=-2 must scale to -0.02, got {}",
            zone.pan
        );
        assert!(
            (zone.ampeg_sustain.unwrap_or(-1.0) - 0.5).abs() < 1e-5,
            "SFZ ampeg_sustain=50 must scale to 0.5, got {:?}",
            zone.ampeg_sustain
        );
    }
}

#[test]
#[cfg(feature = "super-nodes")]
fn test_sfz_opcode_propagation_loop_bounds_and_choke_groups() {
    use tonband::graph::LoopMode;

    let sfz_text = r"
<global> pan=100 ampeg_sustain=75
<region> sample=open hat.wav key=46 offset=100 end=1000 loop_start=200 loop_end=800 loop_mode=loop_continuous group=1 off_by=2
<region> sample=pad_bidir.wav key=60 loop_mode=loop_bidirectional offset=250 end=2000 loop_start=500 loop_end=1500 pan=-50
";
    let regions = SfzParser::parse(sfz_text);
    assert_eq!(regions.len(), 2);

    // Region 0: loop_continuous with offset/end/loop_start/loop_end & group/off_by.
    let (zone0, art0) = regions[0].to_sample_zone_and_articulation(2_000);
    assert_eq!(zone0.loop_mode, LoopMode::Forward);
    assert!((zone0.pan - 1.0).abs() < 1e-5, "pan=100 -> 1.0");
    assert!((zone0.ampeg_sustain.expect("sustain") - 0.75).abs() < 1e-5);
    assert!((zone0.offset - 0.05).abs() < 1e-5, "100 / 2000 = 0.05");
    assert!((zone0.end - 0.50).abs() < 1e-5, "1000 / 2000 = 0.50");
    assert!((zone0.loop_start - 0.10).abs() < 1e-5, "200 / 2000 = 0.10");
    assert!((zone0.loop_end - 0.40).abs() < 1e-5, "800 / 2000 = 0.40");
    assert_eq!(art0.exclusive_group, Some(1));
    assert_eq!(art0.off_by, Some(2));

    // Relative-inferred fallback when calling plain to_sample_zone() (divides by end=1000).
    let inferred = regions[0].to_sample_zone();
    assert!((inferred.offset - 0.1).abs() < 1e-5);
    assert!((inferred.end - 1.0).abs() < 1e-5);
    assert!((inferred.loop_start - 0.2).abs() < 1e-5);
    assert!((inferred.loop_end - 0.8).abs() < 1e-5);

    // Region 1: loop_bidirectional maps to PingPong and overrides global pan.
    let zone1 = regions[1].to_sample_zone_with_frames(4_000);
    assert_eq!(zone1.loop_mode, LoopMode::PingPong);
    assert!((zone1.pan - (-0.5)).abs() < 1e-5, "pan=-50 -> -0.5");
    assert!((zone1.offset - 0.0625).abs() < 1e-5);
    assert!((zone1.end - 0.5).abs() < 1e-5);
    assert!((zone1.loop_start - 0.125).abs() < 1e-5);
    assert!((zone1.loop_end - 0.375).abs() < 1e-5);
}
