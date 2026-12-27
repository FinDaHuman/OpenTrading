//! The bundled playbooks: compiled code.

mod common;
mod kiem_chung;
mod nganh;
mod sang_loc;
mod tranh_bien;

use super::Playbook;
use std::sync::Arc;

pub fn playbooks() -> Vec<Arc<dyn Playbook>> {
    vec![
        Arc::new(sang_loc::SangLoc),
        Arc::new(kiem_chung::KiemChung),
        Arc::new(tranh_bien::TranhBien),
        Arc::new(nganh::Nganh),
    ]
}
