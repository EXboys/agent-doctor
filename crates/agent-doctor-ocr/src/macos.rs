//! Read printed words from a local image with Vision (no extra model or key).

#![allow(unexpected_cfgs)]

use objc2::encode::{Encode, Encoding};
use objc2::msg_send;
use objc2::runtime::{AnyClass, AnyObject};
use objc2_foundation::NSString;
use std::ffi::CStr;
use std::path::Path;
use std::ptr;

use crate::TextBox;

#[link(name = "Vision", kind = "framework")]
extern "C" {}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct VisionPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct VisionSize {
    width: f64,
    height: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct VisionRect {
    origin: VisionPoint,
    size: VisionSize,
}

unsafe impl Encode for VisionPoint {
    const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
}

unsafe impl Encode for VisionSize {
    const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
}

unsafe impl Encode for VisionRect {
    const ENCODING: Encoding =
        Encoding::Struct("CGRect", &[VisionPoint::ENCODING, VisionSize::ENCODING]);
}

fn require_class(name: &CStr) -> Option<&'static AnyClass> {
    AnyClass::get(name)
}

unsafe fn nsstring_to_rust(value: *mut AnyObject) -> String {
    if value.is_null() {
        return String::new();
    }
    let utf8: *const std::ffi::c_char = msg_send![value, UTF8String];
    if utf8.is_null() {
        return String::new();
    }
    std::ffi::CStr::from_ptr(utf8)
        .to_string_lossy()
        .trim()
        .to_string()
}

pub fn recognize_text(path: &Path) -> (bool, String) {
    let boxes = recognize_boxes(path);
    let text = boxes
        .into_iter()
        .map(|b| b.text)
        .collect::<Vec<_>>()
        .join("\n");
    (!text.is_empty(), text)
}

pub fn recognize_boxes(path: &Path) -> Vec<TextBox> {
    unsafe { recognize_boxes_inner(path) }
}

unsafe fn recognize_boxes_inner(path: &Path) -> Vec<TextBox> {
    let Some(url_class) = require_class(c"NSURL") else {
        return Vec::new();
    };
    let Some(handler_class) = require_class(c"VNImageRequestHandler") else {
        return Vec::new();
    };
    let Some(request_class) = require_class(c"VNRecognizeTextRequest") else {
        return Vec::new();
    };
    let Some(array_class) = require_class(c"NSArray") else {
        return Vec::new();
    };

    let path_ns = NSString::from_str(&path.to_string_lossy());
    let url: *mut AnyObject = msg_send![url_class, fileURLWithPath: &*path_ns];
    if url.is_null() {
        return Vec::new();
    }

    let handler_alloc: *mut AnyObject = msg_send![handler_class, alloc];
    let nil: *mut AnyObject = ptr::null_mut();
    let handler: *mut AnyObject = msg_send![handler_alloc, initWithURL: url, options: nil];
    if handler.is_null() {
        return Vec::new();
    }

    let request_alloc: *mut AnyObject = msg_send![request_class, alloc];
    let request: *mut AnyObject = msg_send![request_alloc, init];
    if request.is_null() {
        return Vec::new();
    }
    // VNRequestTextRecognitionLevelAccurate = 0
    let _: () = msg_send![request, setRecognitionLevel: 0u64];
    let _: () = msg_send![request, setUsesLanguageCorrection: true];
    // Explicitly include Simplified Chinese + English so CJK UI labels are always read.
    let zh = NSString::from_str("zh-Hans");
    let en = NSString::from_str("en-US");
    let lang_objs: [*const AnyObject; 2] = [
        (&*zh as *const NSString).cast(),
        (&*en as *const NSString).cast(),
    ];
    let langs: *mut AnyObject =
        msg_send![array_class, arrayWithObjects: lang_objs.as_ptr(), count: 2usize];
    if !langs.is_null() {
        let _: () = msg_send![request, setRecognitionLanguages: langs];
    }

    let requests: *mut AnyObject = msg_send![array_class, arrayWithObject: request];
    let mut err: *mut AnyObject = ptr::null_mut();
    let ok: bool = msg_send![handler, performRequests: requests, error: &mut err];
    if !ok {
        return Vec::new();
    }

    let observations: *mut AnyObject = msg_send![request, results];
    let mut out: Vec<TextBox> = Vec::new();
    if !observations.is_null() {
        let count: usize = msg_send![observations, count];
        for index in 0..count {
            let obs: *mut AnyObject = msg_send![observations, objectAtIndex: index];
            if obs.is_null() {
                continue;
            }
            let candidates: *mut AnyObject = msg_send![obs, topCandidates: 1usize];
            if candidates.is_null() {
                continue;
            }
            let first: *mut AnyObject = msg_send![candidates, firstObject];
            if first.is_null() {
                continue;
            }
            let string: *mut AnyObject = msg_send![first, string];
            let line = nsstring_to_rust(string);
            if line.is_empty() {
                continue;
            }
            let confidence: f32 = msg_send![first, confidence];
            let rect: VisionRect = msg_send![obs, boundingBox];
            let w = rect.size.width.clamp(0.0, 1.0);
            let h = rect.size.height.clamp(0.0, 1.0);
            let x = rect.origin.x.clamp(0.0, 1.0);
            // Vision uses bottom-left origin; convert to top-left origin.
            let y = (1.0 - rect.origin.y - h).clamp(0.0, 1.0);
            out.push(TextBox {
                text: line,
                x,
                y,
                width: w,
                height: h,
                confidence,
            });
        }
    }

    out
}
