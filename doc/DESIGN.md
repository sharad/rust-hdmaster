# Design

## 1. Purpose and boundaries

`rust-hdmaster` provides a common system for generating and deriving
cryptographic keys, serializing them into application-usable formats,
and exposing results through a managed FUSE filesystem.

Its four main subsystems are:

1.  **Core** --- key material, seeds, derivation paths, nodes, and
    common key-generation concepts.
2.  **Providers** --- pluggable implementations for concrete algorithms
    and derivation schemes.
3.  **Serialization** --- conversion from internal key objects into
    external encodings.
4.  **FUSE** --- filesystem operations that map directory paths to
    generation contexts and expose virtual `key` and `pub` files.

Cryptographic derivation must not depend on FUSE. Providers must not own
filesystem behavior. Serializers must not decide which key is requested.
FUSE must not implement cryptographic algorithms.

## 2. Logical architecture

``` text
             CLI / library API
                    |
          +---------+----------+
          |                    |
       hdmaster               fuse
          |                    |
          |              FUSE filesystem
          |                    |
          |        +-----------+-----------+
          |        |                       |
          |   BackingStore            Virtual policy
          |        |                       |
          |        +-----------+-----------+
          |                    |
          |                Generator
          |                    |
          +--------------------+
                    |
             Generation request
                    |
             Provider registry
                    |
          Concrete key provider
                    |
                Key / node
                    |
                Serializer
                    |
              Output bytes
```

This is a logical view; exact request types and call signatures may
evolve.

## 3. Core --- `src/core`

The core defines domain concepts shared across key families.

  Module            Responsibility
  ----------------- ------------------------------------------------
  `seed.rs`         Seed/master material and its lifecycle
  `path.rs`         Derivation-path representation and validation
  `derivation.rs`   Derivation abstractions and operations
  `key.rs`          Key material and key-level abstractions
  `node.rs`         HD node representation and child relationships
  `error.rs`        Core error types
  `mod.rs`          Module exports

### Algorithm families

The design targets elliptic-curve keys, RSA, and potentially other key
families. Their semantics differ:

-   HD-capable elliptic-curve algorithms may use BIP-32 or SLIP-0010
    where supported.
-   RSA generation is generally a direct key-generation operation with
    parameters of its own. It should not be represented as BIP-32 or
    SLIP-0010 derivation.
-   Other algorithms may have distinct generation, derivation, and
    serialization capabilities.

The core should express shared lifecycle concepts without claiming that
every algorithm supports every operation.

The core should not know about FUSE inode numbers, mountpoints,
filesystem permissions, or command-line parsing.

## 4. Providers --- `src/provider`

Providers implement concrete algorithm/derivation combinations and are
resolved through the provider registry.

The current source tree includes:

  Derivation scheme   Algorithm
  ------------------- -----------
  BIP-32              secp256k1
  SLIP-0010           Ed25519
  SLIP-0010           P-256

A provider adapts a generic core request to a concrete cryptographic
implementation. It should declare its supported algorithm and derivation
identity, validate requests, and return key/node material in a form the
serializer layer can consume.

Provider identity may need to distinguish:

-   algorithm;
-   derivation scheme;
-   variant or network-specific behavior, where that changes derivation.

The registry is the central selection point. New implementations should
be added as providers rather than introducing algorithm-specific
branches throughout the core or FUSE code.

RSA should be supported through a provider contract that permits direct
key generation without requiring HD child derivation. The abstraction
must not force every provider to implement operations that do not apply
to it.

## 5. Serialization --- `src/serialize`

Serialization converts internal key material into external
representations. It is independent of the algorithm-selection and
derivation process.

Potential output families include PEM, DER, OpenSSH, and OpenPGP. They
are not interchangeable: base64-encoding raw private-key bytes does not
make them valid PEM, OpenSSH, or OpenPGP keys. Each format requires its
proper structure, identifiers, metadata, and encoding rules.

The serializer should distinguish private and public output and reject
unsupported key/format combinations. The FUSE filenames `key` and `pub`
identify the output role, not necessarily the serialization format.
Format selection belongs to the generation context or an explicit
default.

## 6. FUSE --- `src/fuse`

The FUSE subsystem presents a managed view over a backing directory,
augmented with generated virtual files.

  -----------------------------------------------------------------------
  Module                              Responsibility
  ----------------------------------- -----------------------------------
  `backing.rs`                        Access to the underlying directory
                                      tree

  `fs.rs`                             FUSE callbacks and filesystem
                                      behavior

  `generator.rs`                      Generates bytes for virtual files

  `inode.rs`                          Maps normalized paths to inode
                                      numbers

  `policy.rs`                         Decides whether virtual files are
                                      exposed in a directory

  `vfs.rs`                            VFS/session or filesystem
                                      composition support
  -----------------------------------------------------------------------

The executable entry point is `src/bin/fuse.rs`.

### Backing directory

Ordinary files and directories from the backing tree are visible through
the mount. The FUSE layer does not need to copy them; it presents a
filesystem view.

### Virtual files

The reserved names are:

-   `key` --- private-key output;
-   `pub` --- public-key output.

They need not exist physically in the backing directory. When the policy
exposes virtual files in a directory, FUSE must consistently handle them
through directory enumeration, lookup, attributes, open, and read.

The policy is evaluated for the containing directory.
`AlwaysExposePolicy` is the initial implementation. A future policy can
inspect the directory path and resolved generation context to decide
whether virtual entries should appear.

When virtual exposure is active, physical backing entries named `key`
and `pub` are hidden to avoid collisions with the virtual entries. When
exposure is inactive, normal backing semantics can apply.

### Path-to-request mapping

A directory path is intended to identify a generation context. A single
path parser/resolver should translate the path into a typed request. A
conceptual request may include:

``` text
GenerationRequest
├── provider identity
│   ├── algorithm
│   ├── derivation scheme
│   └── variant (when applicable)
├── derivation path (when applicable)
└── output format
```

This is a conceptual model, not a claim that the current code already
defines this exact struct. Path interpretation should not be duplicated
across `lookup`, `getattr`, `open`, and `read`.

### Inodes and directory enumeration

FUSE clients enumerate directories and then resolve entries. The
implementation must keep `lookup`, `getattr`, `opendir`, `readdir`,
`readdirplus`, `open`, and `read` consistent.

A path should map to a stable inode for the mount lifetime. `.` refers
to the current directory; `..` refers to its parent, except at root
where it refers to root. Directory offsets must be consistent across
partial reads. Virtual entries must be included only when the policy
exposes them.

### Current behavior

The current FUSE implementation is read-only: it lists and reads backing
files and virtual output, while write operations are rejected. Helper
methods in the backing layer do not imply that writable FUSE operations
are currently supported.

## 7. Self-mounting and pinned backing directory

A target capability is mounting the FUSE view on the same directory used
as the backing root, for example:

``` text
backing directory: /home/user/project/src
mountpoint:        /home/user/project/src
```

This cannot safely rely on ordinary path resolution after the mount.
Once the mount covers the directory, resolving
`/home/user/project/src/file` reaches the FUSE mount and may recurse
into the filesystem.

The backing layer must retain a stable reference to the original
directory, such as an open directory file descriptor acquired before
mounting. All backing operations must then be relative to that
descriptor (using `openat`-style operations), rather than reconstructing
absolute paths through the mountpoint.

### Status

The `BackingStore` has introduced a `root_fd` and opens the root
directory during construction. That descriptor only solves the problem
when metadata, file reads, directory enumeration, and other operations
actually use it. If methods still call `fs::metadata(root.join(path))`
or `File::open(root.join(path))`, they still resolve through the
mountpoint.

Therefore self-mounting should be considered not implemented until
descriptor-relative access is complete and tested.

Descriptor-relative access should also enforce confinement: reject
traversal outside the root, avoid following untrusted symlinks outside
the tree, and keep the root descriptor alive for the full mount
lifetime. Where available, `openat2` resolution constraints can help;
otherwise, component-by-component descriptor walking needs careful
implementation.

## 8. Virtual-file request lifecycle

The intended flow when an application reads `some/path/key` is:

``` text
Application reads <directory>/key
              |
              v
          FUSE lookup
              |
              v
     Resolve containing path
              |
              v
       Apply exposure policy
              |
              v
      Parse path into request
              |
              v
    Resolve provider in registry
              |
              v
       Generate / derive key
              |
              v
       Serialize private key
              |
              v
        Return bytes to read
```

Reading `pub` follows the same flow but requests public-key
serialization.

If `key` and `pub` are intended to be a pair, both must refer to the
same logical key request. Deterministic derivation from the same seed
and path can provide this; a cache is another option but requires
explicit secret-lifetime and invalidation rules.

## 9. Security considerations

### Secret handling

-   Never log seeds, mnemonics, passphrases, private-key bytes, or
    private-key text.
-   Minimize secret copies and zeroize buffers where practical.
-   Avoid persistent private-key caching unless explicitly configured.
-   Define whether repeated reads regenerate output or reuse the same
    logical key.
-   Apply restrictive permissions to exported private-key material.

### Path handling

-   Define whether paths are UTF-8 or byte-oriented.
-   Validate every component before interpreting it as an algorithm,
    provider, variant, or derivation instruction.
-   Reject traversal outside the backing root.
-   Avoid symlink races and unintended symlink escape.
-   Parse and validate the complete generation request before invoking a
    provider.

### Serialization

-   Use correct format-specific structures and established libraries.
-   Do not treat base64 as a substitute for PEM/OpenSSH/OpenPGP
    conversion.
-   Keep private and public serialization distinct.
-   Return explicit errors for unsupported combinations.

### FUSE operations

-   Define which users may access the mount.
-   Do not enable broad access such as `allow_other` without a
    deliberate permission model.
-   Handle unmount and shutdown cleanly.
-   Consider kernel attribute/data caching if generated output can vary.
-   Keep the backing root descriptor alive throughout the mount
    lifetime.

## 10. Extension points

The architecture can grow to support:

-   more elliptic-curve algorithms and derivation schemes;
-   RSA and other non-HD key-generation providers;
-   additional serializers and application-specific output formats;
-   path-aware exposure policies;
-   a documented, versionable path grammar;
-   configurable seed sources and generation contexts;
-   optional caching with explicit secret-lifetime rules;
-   self-mounting after descriptor-relative backing access is complete;
-   writable backing passthrough, if deliberately designed and secured.

## 11. Guiding principles

1.  Core owns cryptographic domain concepts.
2.  Providers implement concrete algorithms and derivation behavior.
3.  Serializers own external key encodings.
4.  FUSE translates filesystem operations into generation requests.
5.  One path resolver owns path-to-request interpretation.
6.  The backing store accesses the original tree independently of the
    mounted namespace.
7.  Private-key handling is explicit, minimal, and security-conscious.
