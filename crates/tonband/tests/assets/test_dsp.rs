#![no_std]

use core::{
    panic::PanicInfo,
    ptr::{addr_of, addr_of_mut},
};

const BUFFER_SAMPLES: usize = 1024;
const PARAM_COUNT: usize = 4;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        core::hint::spin_loop();
    }
}

static mut INPUT: [f32; BUFFER_SAMPLES] = [0.0; BUFFER_SAMPLES];
static mut OUTPUT: [f32; BUFFER_SAMPLES] = [0.0; BUFFER_SAMPLES];
static mut PARAMS: [f32; PARAM_COUNT] = [0.0; PARAM_COUNT];

// SAFETY: Exported WASM DSP test fixture symbol with unique name and no conflicting definitions.
#[unsafe(no_mangle)]
pub extern "C" fn get_input_ptr() -> *mut f32 {
    addr_of_mut!(INPUT).cast::<f32>()
}

// SAFETY: Exported WASM DSP test fixture symbol with unique name and no conflicting definitions.
#[unsafe(no_mangle)]
pub extern "C" fn get_output_ptr() -> *mut f32 {
    addr_of_mut!(OUTPUT).cast::<f32>()
}

// SAFETY: Exported WASM DSP test fixture symbol with unique name and no conflicting definitions.
#[unsafe(no_mangle)]
pub extern "C" fn get_params_ptr() -> *mut f32 {
    addr_of_mut!(PARAMS).cast::<f32>()
}

// SAFETY: Exported WASM DSP test fixture entry point with unique name and no conflicting definitions.
#[unsafe(no_mangle)]
pub extern "C" fn process(frames: i32, channels: i32, _delta_time: f32) {
    if frames <= 0 || channels <= 0 {
        return;
    }
    let Some(raw_len) = (frames as usize).checked_mul(channels as usize) else {
        return;
    };
    let len = raw_len.min(BUFFER_SAMPLES);
    // SAFETY: `len <= BUFFER_SAMPLES` and WASM test module executes single-threaded on disjoint arrays.
    unsafe {
        let input = core::slice::from_raw_parts(addr_of!(INPUT).cast::<f32>(), len);
        let output = core::slice::from_raw_parts_mut(addr_of_mut!(OUTPUT).cast::<f32>(), len);
        let params = core::slice::from_raw_parts(addr_of!(PARAMS).cast::<f32>(), PARAM_COUNT);

        let gain = params[0];
        for i in 0..len {
            output[i] = input[i] * gain;
        }
    }
}
