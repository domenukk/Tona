//! Shared helpers for loading Scala (.scl) and keyboard mapping (.kbm)
//! tuning files into a `Tuning` table.

use alloc::sync::Arc;

use crate::tuning::{KeyboardMapping, Tuning};

/// Default 12-tone equal temperament scale definition in Scala format.
pub const DEFAULT_12TET_SCL: &str = "! 12-TET\n12-TET\n12\n100.0\n200.0\n300.0\n400.0\n500.0\n600.0\n700.0\n800.0\n900.0\n1000.0\n1100.0\n2/1\n";

/// Parse and apply a Scala (.scl) tuning definition.
///
/// On success the existing tuning table is replaced with the new one.
/// On failure (invalid UTF-8 or parse error) the table is left unchanged.
pub fn apply_load_scl(tuning_table: &mut Option<Arc<Tuning>>, data: &[u8]) {
    // NOLINT: invalid UTF-8 or SCL parse error intentionally leaves the tuning table unchanged — a documented, tested contract (see test_apply_load_scl_invalid_data_leaves_table_unchanged)
    if let Ok(data_str) = core::str::from_utf8(data)
        && let Ok(tuning) = Tuning::from_scl(data_str, None)
    {
        *tuning_table = Some(Arc::new(tuning));
    }
}

/// Parse and apply a keyboard mapping (.kbm) definition.
///
/// If a tuning table already exists the mapping is applied to it.
/// Otherwise a default 12-TET scale is created first, then the mapping
/// is applied.
/// On failure (invalid UTF-8 or parse error) the table is left unchanged.
pub fn apply_load_kbm(tuning_table: &mut Option<Arc<Tuning>>, data: &[u8]) {
    // NOLINT: invalid UTF-8 or KBM parse error intentionally leaves the tuning table unchanged — a documented, tested contract
    if let Ok(data_str) = core::str::from_utf8(data)
        && let Ok(kbm) = KeyboardMapping::from_kbm(data_str)
    {
        if let Some(tuning) = tuning_table {
            let tuning_mut = Arc::make_mut(tuning);
            tuning_mut.set_keyboard_mapping(kbm);
        // NOLINT: DEFAULT_12TET_SCL is a known-valid constant, so from_scl cannot fail here; the else simply leaves the table unset if it ever did
        } else if let Ok(mut tuning) = Tuning::from_scl(DEFAULT_12TET_SCL, None) {
            tuning.set_keyboard_mapping(kbm);
            *tuning_table = Some(Arc::new(tuning));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID_19TET_SCL: &str = "! 19-TET\n19-TET\n19\n63.158\n126.316\n189.474\n252.632\n315.789\n378.947\n442.105\n505.263\n568.421\n631.579\n694.737\n757.895\n821.053\n884.211\n947.368\n1010.526\n1073.684\n1136.842\n2/1\n";

    // A minimal valid KBM that remaps reference to A4=432 Hz
    const VALID_KBM: &str =
        "! Custom mapping\n12\n0\n127\n69\n69\n432.0\n12\n0\n1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n";

    #[test]
    fn test_apply_load_scl_sets_tuning_table() {
        let mut table: Option<Arc<Tuning>> = None;
        apply_load_scl(&mut table, VALID_19TET_SCL.as_bytes());
        assert!(
            table.is_some(),
            "Valid SCL data should create a tuning table"
        );
    }

    #[test]
    fn test_apply_load_scl_invalid_data_leaves_table_unchanged() {
        let mut table: Option<Arc<Tuning>> = None;
        apply_load_scl(&mut table, b"not a valid scl file");
        assert!(table.is_none(), "Invalid SCL should not set tuning table");

        // Also test with existing tuning: it should remain unchanged
        apply_load_scl(&mut table, VALID_19TET_SCL.as_bytes());
        assert!(table.is_some());
        let freq_before = table.as_ref().unwrap().note_to_freq(69);
        apply_load_scl(&mut table, b"\xff\xfe invalid utf8");
        let freq_after = table.as_ref().unwrap().note_to_freq(69);
        assert!(
            (freq_before - freq_after).abs() < f32::EPSILON,
            "Invalid UTF-8 should leave table unchanged"
        );
    }

    #[test]
    fn test_apply_load_scl_frequency_differs_from_12tet() {
        let mut table: Option<Arc<Tuning>> = None;
        apply_load_scl(&mut table, VALID_19TET_SCL.as_bytes());
        let tuning = table.as_ref().unwrap();

        // In 19-TET, the interval above A4 is ~63.158 cents (vs 100 cents in 12-TET).
        // So note 70 should be closer to A4 than in 12-TET (466.16 Hz).
        let freq_70 = tuning.note_to_freq(70);
        let standard_12tet_70 = 440.0_f32 * 2.0_f32.powf(1.0 / 12.0); // ~466.16
        assert!(
            (freq_70 - standard_12tet_70).abs() > 1.0,
            "19-TET note 70 ({freq_70} Hz) should differ from 12-TET ({standard_12tet_70} Hz)"
        );
    }

    #[test]
    fn test_apply_load_kbm_creates_default_12tet_when_none() {
        let mut table: Option<Arc<Tuning>> = None;
        apply_load_kbm(&mut table, VALID_KBM.as_bytes());
        // Should have created a tuning table with default 12-TET + the mapping
        assert!(
            table.is_some(),
            "KBM with no existing tuning should create a new 12-TET table"
        );
    }

    #[test]
    fn test_apply_load_kbm_modifies_existing_tuning() {
        let mut table: Option<Arc<Tuning>> = None;
        apply_load_scl(&mut table, VALID_19TET_SCL.as_bytes());
        let freq_before = table.as_ref().unwrap().note_to_freq(60);

        apply_load_kbm(&mut table, VALID_KBM.as_bytes());
        let freq_after = table.as_ref().unwrap().note_to_freq(60);

        // KBM remaps reference frequency to 432 Hz at note 69.
        // Frequency of note 60 should change because reference pitch changed.
        assert!(
            (freq_before - freq_after).abs() > 0.1,
            "KBM should modify frequencies: before={freq_before}, after={freq_after}"
        );
    }
}
