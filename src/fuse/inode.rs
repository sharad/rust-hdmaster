


pub const ROOT_INODE: u64 = 1;
pub const KEY_INODE: u64 = 2;
pub const PUB_INODE: u64 = 3;

pub fn inode_for_name(name: &str) -> Option<u64> {
    match name {
        "key" => Some(KEY_INODE),
        "pub" => Some(PUB_INODE),
        _ => None,
    }
}

