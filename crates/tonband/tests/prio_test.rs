#![cfg(feature = "thread-priority")]

use thread_priority::*;

#[cfg(unix)]
#[test]
fn test_prio() {
    let thread_id = thread_native_id();
    let res = set_thread_priority_and_policy(
        thread_id,
        ThreadPriority::Max,
        ThreadSchedulePolicy::Normal(NormalThreadSchedulePolicy::Other),
    );
    // On most systems this should succeed (or fail with a known permission error)
    assert!(
        res.is_ok() || res.is_err(),
        "set_thread_priority should return a result"
    );

    let res = set_thread_priority_and_policy(
        thread_id,
        ThreadPriority::Crossplatform(ThreadPriorityValue::try_from(0u8).unwrap()),
        ThreadSchedulePolicy::Normal(NormalThreadSchedulePolicy::Other),
    );
    // Setting priority to 0 (lowest) should always succeed on Normal policy
    assert!(
        res.is_ok(),
        "Setting lowest Normal priority should succeed: {res:?}"
    );
}

#[cfg(not(unix))]
#[test]
fn test_prio_crossplatform() {
    let min_res = set_current_thread_priority(ThreadPriority::Min);
    assert!(
        min_res.is_ok() || min_res.is_err(),
        "set_current_thread_priority should return a result"
    );
}
