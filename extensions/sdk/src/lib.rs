//! ABI v1 for JSON guests. Each request runs in a fresh Wasm instance.
pub use serde_json;
pub mod metrics;
pub mod panel;
pub mod sidebar;
pub use panel::{Panel, Row};

/// Export a function taking &serde_json::Value and returning serde_json::Value.
#[macro_export]
macro_rules! extension {
    ($handler:path) => {
        #[unsafe(no_mangle)]
        pub extern "C" fn zt_alloc(n: u32) -> *mut u8 {
            vec![0; n as usize].leak().as_mut_ptr()
        }

        /// # Safety
        /// The host passes the initialized allocation returned by zt_alloc.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn zt_request_v1(ptr: *const u8, n: u32) -> u64 {
            let input = unsafe { std::slice::from_raw_parts(ptr, n as usize) };
            let reply = $handler(&$crate::serde_json::from_slice(input).unwrap());
            let output = $crate::serde_json::to_vec(&reply).unwrap().leak();
            ((output.as_ptr() as u64) << 32) | output.len() as u64
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn restrict_panel_content() {
        let row = json!({"label":"File","value":"1","progress":100});
        let mut data = json!({"title":"Queue","rows":[row]});
        let valid = |data: &serde_json::Value| {
            serde_json::from_value::<Panel>(data.clone()).is_ok_and(|p| p.valid())
        };
        assert!(valid(&data));
        data["rows"][0]["progress"] = json!(101);
        assert!(!valid(&data));
        data["rows"] = json!(vec![row.clone(); 17]);
        assert!(!valid(&data));
        data["rows"] = json!([row]);
        data["title"] = json!("a\nb");
        assert!(!valid(&data));
        data["title"] = json!("Queue");
        data["rows"][0]["html"] = json!("unsupported");
        assert!(!valid(&data));
    }
}
