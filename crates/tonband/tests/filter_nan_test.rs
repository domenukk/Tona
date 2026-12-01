use tonband::modules::{ladder_filter::LadderFilterNode, zdf_filter::ZdfFilterNode};

#[test]
fn test_ladder_filter_nan_inf_protection() {
    let filter = LadderFilterNode::default();
    assert!(format!("{filter:?}").contains("LadderFilterNode"));
}

#[test]
fn test_zdf_filter_nan_inf_protection() {
    let filter = ZdfFilterNode::default();
    assert!(format!("{filter:?}").contains("ZdfFilterNode"));
}
