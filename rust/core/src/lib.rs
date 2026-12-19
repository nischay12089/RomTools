//! RomTools core: every ROM format operation, no UI. CLI and GUI call into this.

pub mod project;    // project folders: input/, output/, config/, extracted partitions
pub mod progress;   // progress + cancel callback shared by every long operation

pub mod sparse;      // Android sparse <-> raw
pub mod sparsechunk; // raw <-> sparsechunk.N
pub mod sdat;        // .dat/.dat.br + transfer.list <-> raw
pub mod zstd_tools;  // zstd compress/decompress

pub mod lp;          // super.img (liblp metadata) unpack/repack
pub mod payload;     // payload.bin / OTA.zip extract
pub mod bootimg;     // boot / vendor_boot / recovery unpack + repack

pub mod ext4;        // ext4 read + extract
pub mod erofs;       // erofs read + extract
pub mod fsmeta;      // fs_config / file_contexts / symlink manifests, merge, autogen

pub mod external;    // Tier B: run bundled external tools where available
