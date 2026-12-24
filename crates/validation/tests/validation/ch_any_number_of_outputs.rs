// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case CH: a node of 200 outputs: a write of one runs only that output's readers (spec §3.7, §7.6).

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use lithia::{DerivedHandle, node};

use crate::common::{counter, runs};

#[lithia::test]
async fn case_ch_any_number_of_outputs() {
    let big = node!(f0: 0u32, f1: 0u32, f2: 0u32, f3: 0u32, f4: 0u32, f5: 0u32, f6: 0u32, f7: 0u32, f8: 0u32, f9: 0u32, f10: 0u32, f11: 0u32, f12: 0u32, f13: 0u32, f14: 0u32, f15: 0u32, f16: 0u32, f17: 0u32, f18: 0u32, f19: 0u32, f20: 0u32, f21: 0u32, f22: 0u32, f23: 0u32, f24: 0u32, f25: 0u32, f26: 0u32, f27: 0u32, f28: 0u32, f29: 0u32, f30: 0u32, f31: 0u32, f32: 0u32, f33: 0u32, f34: 0u32, f35: 0u32, f36: 0u32, f37: 0u32, f38: 0u32, f39: 0u32, f40: 0u32, f41: 0u32, f42: 0u32, f43: 0u32, f44: 0u32, f45: 0u32, f46: 0u32, f47: 0u32, f48: 0u32, f49: 0u32, f50: 0u32, f51: 0u32, f52: 0u32, f53: 0u32, f54: 0u32, f55: 0u32, f56: 0u32, f57: 0u32, f58: 0u32, f59: 0u32, f60: 0u32, f61: 0u32, f62: 0u32, f63: 0u32, f64: 0u32, f65: 0u32, f66: 0u32, f67: 0u32, f68: 0u32, f69: 0u32, f70: 0u32, f71: 0u32, f72: 0u32, f73: 0u32, f74: 0u32, f75: 0u32, f76: 0u32, f77: 0u32, f78: 0u32, f79: 0u32, f80: 0u32, f81: 0u32, f82: 0u32, f83: 0u32, f84: 0u32, f85: 0u32, f86: 0u32, f87: 0u32, f88: 0u32, f89: 0u32, f90: 0u32, f91: 0u32, f92: 0u32, f93: 0u32, f94: 0u32, f95: 0u32, f96: 0u32, f97: 0u32, f98: 0u32, f99: 0u32, f100: 0u32, f101: 0u32, f102: 0u32, f103: 0u32, f104: 0u32, f105: 0u32, f106: 0u32, f107: 0u32, f108: 0u32, f109: 0u32, f110: 0u32, f111: 0u32, f112: 0u32, f113: 0u32, f114: 0u32, f115: 0u32, f116: 0u32, f117: 0u32, f118: 0u32, f119: 0u32, f120: 0u32, f121: 0u32, f122: 0u32, f123: 0u32, f124: 0u32, f125: 0u32, f126: 0u32, f127: 0u32, f128: 0u32, f129: 0u32, f130: 0u32, f131: 0u32, f132: 0u32, f133: 0u32, f134: 0u32, f135: 0u32, f136: 0u32, f137: 0u32, f138: 0u32, f139: 0u32, f140: 0u32, f141: 0u32, f142: 0u32, f143: 0u32, f144: 0u32, f145: 0u32, f146: 0u32, f147: 0u32, f148: 0u32, f149: 0u32, f150: 0u32, f151: 0u32, f152: 0u32, f153: 0u32, f154: 0u32, f155: 0u32, f156: 0u32, f157: 0u32, f158: 0u32, f159: 0u32, f160: 0u32, f161: 0u32, f162: 0u32, f163: 0u32, f164: 0u32, f165: 0u32, f166: 0u32, f167: 0u32, f168: 0u32, f169: 0u32, f170: 0u32, f171: 0u32, f172: 0u32, f173: 0u32, f174: 0u32, f175: 0u32, f176: 0u32, f177: 0u32, f178: 0u32, f179: 0u32, f180: 0u32, f181: 0u32, f182: 0u32, f183: 0u32, f184: 0u32, f185: 0u32, f186: 0u32, f187: 0u32, f188: 0u32, f189: 0u32, f190: 0u32, f191: 0u32, f192: 0u32, f193: 0u32, f194: 0u32, f195: 0u32, f196: 0u32, f197: 0u32, f198: 0u32, f199: 0u32);
    let (near, far): (Arc<AtomicU32>, Arc<AtomicU32>) = (counter(), counter());
    let _near: DerivedHandle<u32> = node!(|big.f150| {
        near.fetch_add(1, Ordering::SeqCst);
        *big.f150.get()
    });
    let _far: DerivedHandle<u32> = node!(|big.f3| {
        far.fetch_add(1, Ordering::SeqCst);
        *big.f3.get()
    });
    lithia::flush().await;
    big.f150.set(1);
    lithia::flush().await;
    assert_eq!((runs(&near), runs(&far)), (2, 1));
    assert_eq!(*big.f199.get(), 0);
}
