//! Adds 1 to `key` in a JSON file, `times` times: `increment <file> <key> <times>`. Run beside another
//! version of OpenTrading doing the same, to check that both honour one lock.

use ot_base::store::{Privacy, StoreError, update_json};
use serde_json::json;

fn main() -> Result<(), StoreError> {
    let args: Vec<String> = std::env::args().collect();
    let [_, file, key, times] = args.as_slice() else {
        panic!("increment <file> <key> <times>")
    };
    for _ in 0..times.parse().unwrap_or(1) {
        update_json(file.as_ref(), Privacy::Normal, |o| {
            for k in [key.as_str(), "total"] {
                let next = o.get(k).and_then(|v| v.as_u64()).unwrap_or(0) + 1;
                o.insert(k.into(), json!(next));
            }
        })?;
    }
    Ok(())
}
