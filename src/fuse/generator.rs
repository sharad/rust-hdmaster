use std::path::Path;

use crate::fuse::virtual_file::VirtualFile;

/// Produces the content of a virtual file for one directory.
///
/// The containing directory is the generation context; a generator that
/// performs real key derivation uses it to resolve provider, derivation path
/// and output format. Generators must not persist the produced bytes.
pub trait Generator: Send + Sync {
    fn generate(&self, directory: &Path, file: VirtualFile) -> Vec<u8>;
}

/// Placeholder generator that returns a fixed description of the request.
pub struct FillerGenerator;

impl Generator for FillerGenerator {
    fn generate(&self, directory: &Path, file: VirtualFile) -> Vec<u8> {
        format!("GENERATED {} CONTENT for {}\n", file, directory.display()).into_bytes()
    }
}
