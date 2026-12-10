# rust-hdmaster

`rust-hdmaster` is a Rust-based, extensible hierarchical deterministic
(HD) key-management and key-generation project. It separates
cryptographic operations, algorithm implementations, serialization, and
filesystem access.

## Main subsystems

-   **Core (`src/core`)** --- common key-generation and HD concepts:
    seeds, derivation paths, keys, nodes, and errors. Elliptic-curve HD
    derivation is the current focus. RSA and other key families are
    intended to fit into the broader key-generation model without being
    forced into HD schemes they do not support.
-   **Providers (`src/provider`)** --- plugin-style implementations for
    concrete algorithms and derivation schemes. The current tree
    includes BIP-32/secp256k1 and SLIP-0010/Ed25519 and P-256.
-   **Serialization (`src/serialize`)** --- conversion of internal key
    material into external key encodings. Serialization is separate from
    derivation; PEM, DER, OpenSSH, and OpenPGP are distinct formats and
    require correct format-specific structures.
-   **FUSE (`src/fuse`)** --- a managed virtual filesystem that presents
    a backing directory and adds virtual files named `key` and `pub`.
    These files generate private- and public-key representations
    according to the generation context associated with their directory
    path.

## Source layout

``` text
src/
├── bin/
│   ├── fuse.rs
│   └── hdmaster.rs
├── core/
│   ├── derivation.rs
│   ├── error.rs
│   ├── key.rs
│   ├── mod.rs
│   ├── node.rs
│   ├── path.rs
│   └── seed.rs
├── fuse/
│   ├── backing.rs
│   ├── fs.rs
│   ├── generator.rs
│   ├── inode.rs
│   ├── mod.rs
│   ├── policy.rs
│   └── vfs.rs
├── provider/
│   ├── bip32/
│   │   ├── mod.rs
│   │   └── secp.rs
│   ├── slip10/
│   │   ├── ed25519.rs
│   │   ├── mod.rs
│   │   └── p256.rs
│   ├── mod.rs
│   └── registry.rs
├── serialize/
│   └── mod.rs
└── lib.rs
```

## How the FUSE view works

The mounted view combines ordinary files and directories from a backing
directory with virtual entries supplied by HDMaster. When the exposure
policy allows virtual files in a directory, `key` and `pub` appear in
directory listings even if they do not exist on disk. Opening and
reading these entries invokes the generator.

Conceptually:

``` text
some/path/
├── ordinary-file
├── subdirectory/
├── key       # virtual private-key output
└── pub       # virtual public-key output
```

The current `AlwaysExposePolicy` is an initial policy that exposes the
virtual files in every directory. It can later be replaced with a
path-aware policy that determines which directories represent valid
generation contexts.

The current FUSE implementation is read-only. It supports listing and
reading backing content and virtual output; filesystem mutations are not
currently part of the mounted interface.

## Path-driven generation

The intended model is that a directory path identifies a generation
context. A shared path resolver should translate that path into a typed
request containing the relevant provider/algorithm, derivation scheme
and path, variant where applicable, and output format. FUSE callbacks
should not independently interpret path components.

## Build

``` bash
cargo build
cargo build --bin fuse
```

The FUSE executable requires a Linux FUSE environment and suitable mount
permissions/configuration.

## Security

Private-key output is sensitive. Avoid logging seeds, mnemonics,
private-key bytes, or serialized private keys. Minimize secret copies,
use zeroization where practical, apply restrictive permissions to
exported material, validate path components, and use format-aware
serializers. FUSE is an access interface, not a security boundary by
itself.

## Status and limitations

This document describes the architecture and current direction. The
source tree currently contains elliptic-curve providers and a read-only
FUSE implementation. RSA providers, additional serializers, a finalized
path grammar, and self-mounting over the backing directory should be
treated as future work unless implemented in the relevant modules.

In particular, self-mounting the backing directory on itself requires
all backing operations to use a pinned directory file descriptor
(descriptor-relative access). Merely opening and storing a root
descriptor is not enough if operations still resolve paths through the
mountpoint.

See [DESIGN.md](doc/DESIGN.md) for subsystem boundaries, request flow, FUSE
behavior, and implementation considerations.
