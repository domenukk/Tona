use wide::f32x4;

/// Process audio with gain using SIMD.
///
/// # Safety
/// Pointers must be valid and non-overlapping for `len` floats.
// SAFETY: Caller guarantees `in_ptr` and `out_ptr` are valid, non-overlapping
// pointers to buffers of at least `len` floats.
pub unsafe fn process_gain_simd(in_ptr: *const f32, out_ptr: *mut f32, len: usize, gain: f32) {
    let mut i = 0;
    let gain_v = f32x4::splat(gain);
    while i + 4 <= len {
        let mut arr = [0.0; 4];
        // SAFETY: `i + 4 <= len` is checked by the loop condition; `in_ptr.add(i)`
        // produces a valid pointer within the caller-guaranteed buffer.
        unsafe {
            arr.copy_from_slice(core::slice::from_raw_parts(in_ptr.add(i), 4));
        }
        let in_v = f32x4::from_array(arr);
        let out_v = in_v * gain_v;
        let out_arr: [f32; 4] = out_v.into();
        // SAFETY: `i + 4 <= len` is checked by the loop condition; `out_ptr.add(i)`
        // produces a valid pointer within the caller-guaranteed buffer.
        unsafe {
            core::slice::from_raw_parts_mut(out_ptr.add(i), 4).copy_from_slice(&out_arr);
        }
        i += 4;
    }
    // Remainder
    while i < len {
        // SAFETY: `i < len` is checked by the loop condition; both pointer
        // offsets are within the caller-guaranteed buffer bounds.
        unsafe {
            *out_ptr.add(i) = *in_ptr.add(i) * gain;
        }
        i += 1;
    }
}

#[cfg(test)]
mod tests {
    #[cfg(target_arch = "wasm32")]
    use wasm_bindgen_test::*;

    use super::*;

    #[test]
    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
    fn test_gain_simd() {
        let input = [1.0, 2.0, 3.0, 4.0, 5.0];
        let mut output = [0.0; 5];
        // SAFETY: `input` and `output` are stack arrays with known length;
        // pointers are valid for the entire call duration.
        unsafe {
            process_gain_simd(input.as_ptr(), output.as_mut_ptr(), input.len(), 2.0);
        }
        assert_eq!(output, [2.0, 4.0, 6.0, 8.0, 10.0]);
    }
}
