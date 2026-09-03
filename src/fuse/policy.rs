




use std::path::Path;

pub trait VirtualFilePolicy: Send + Sync {
    fn expose(&self, path: &Path) -> bool;
}

pub struct AlwaysExposePolicy;

impl VirtualFilePolicy for AlwaysExposePolicy {
    fn expose(&self, _path: &Path) -> bool {
        true
    }
}



