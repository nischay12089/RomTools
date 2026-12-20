//! romtools: command-line front end for the RomTools core. Commands run inside one project.
//! Exit codes: 0 ok, 1 error, 2 unsupported (for example f2fs, which needs an external tool).

mod commands;
mod ctx;
mod detect;
mod progress;

use std::io::{self, ErrorKind};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use romtools_core::project::Workspace;

use commands as c;
use ctx::{default_workspace, Ctx};

#[derive(Parser)]
#[command(name = "romtools", version, about = "Unpack, repack and convert Android ROM images")]
struct Cli {
    /// Folder holding the projects [env: ROMTOOLS_WORKSPACE] [default: <exe dir>/workspace]
    #[arg(long, global = true, value_name = "DIR")]
    workspace: Option<PathBuf>,

    /// Project name, or `auto` for the last opened project
    #[arg(short, long, global = true, value_name = "NAME|auto", default_value = "auto")]
    project: String,

    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Create, open, list, delete or clean projects
    Project {
        #[command(subcommand)]
        action: ProjectCmd,
    },
    /// payload.bin and OTA zip files
    Payload {
        #[command(subcommand)]
        action: PayloadCmd,
    },
    /// super.img (dynamic partitions)
    Super {
        #[command(subcommand)]
        action: SuperCmd,
    },
    /// boot, vendor_boot and recovery images
    Boot {
        #[command(subcommand)]
        action: BootCmd,
    },
    /// Unpack an ext4 or erofs image into <project>/<partition>/
    Unpack { image: PathBuf },
    /// Android sparse image conversion
    Sparse {
        #[command(subcommand)]
        action: SparseCmd,
    },
    /// sparsechunk (img2simg -S) pieces
    Chunks {
        #[command(subcommand)]
        action: ChunksCmd,
    },
    /// sdat: new.dat(.br) + transfer.list
    Sdat {
        #[command(subcommand)]
        action: SdatCmd,
    },
    /// zstd compression
    Zstd {
        #[command(subcommand)]
        action: ZstdCmd,
    },
    /// Show what kind of image a file is, with its key fields
    Info { image: PathBuf },
}

#[derive(Subcommand)]
enum ProjectCmd {
    /// Create a project with input/, output/ and config/
    New { name: String },
    /// Open a project and make it the last opened one
    Open { name: String },
    /// List projects (* = last opened)
    List,
    /// Delete a project and everything in it
    Delete { name: String },
    /// Remove generated files; keeps input/ and config/
    Clean,
}

#[derive(Subcommand)]
enum PayloadCmd {
    /// List partitions in payload.bin or an OTA zip
    List { file: PathBuf },
    /// Extract partitions to <project>/output/<name>.img
    Extract {
        file: PathBuf,
        /// Only these partitions, comma separated
        #[arg(long, value_delimiter = ',', value_name = "NAMES")]
        only: Vec<String>,
        /// Worker threads [default: romtools.conf allocated_threads, else all cores]
        #[arg(long, value_name = "N")]
        threads: Option<usize>,
        /// Check each partition after extracting
        #[arg(long)]
        verify: bool,
    },
}

#[derive(Subcommand)]
enum SuperCmd {
    /// List partitions in a super image
    List { image: PathBuf },
    /// Unpack partitions into <project>/super/
    Unpack {
        image: PathBuf,
        /// Only these partitions, comma separated
        #[arg(long, value_delimiter = ',', value_name = "NAMES")]
        only: Vec<String>,
    },
    /// Build output/super.img from <project>/super/*.img and config/dynamic_partitions.conf
    Repack {
        /// Partition names; default is every .img in <project>/super/
        partitions: Vec<String>,
    },
}

#[derive(Subcommand)]
enum BootCmd {
    /// Unpack a boot-style image into <project>/<name>/
    Unpack { image: PathBuf },
    /// Repack a folder made by `boot unpack` into output/<folder>.img
    Repack { dir: PathBuf },
}

#[derive(Subcommand)]
enum SparseCmd {
    /// Sparse image to raw (default output: <name>.raw)
    ToRaw {
        input: PathBuf,
        #[arg(short, long, value_name = "FILE")]
        out: Option<PathBuf>,
    },
    /// Raw image to sparse (default output: <name>.sparse)
    ToSparse {
        input: PathBuf,
        #[arg(short, long, value_name = "FILE")]
        out: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum ChunksCmd {
    /// Merge sparsechunk pieces, in the order given, into one raw image
    Merge {
        #[arg(required = true)]
        files: Vec<PathBuf>,
        #[arg(short, long, value_name = "FILE")]
        out: Option<PathBuf>,
    },
    /// Split a raw image into <name>.0, <name>.1, ... in output/
    Split {
        image: PathBuf,
        #[arg(long, default_value_t = 512, value_name = "MIB")]
        chunk_mib: u64,
    },
}

#[derive(Subcommand)]
enum SdatCmd {
    /// new.dat(.br) + transfer.list (same folder) to raw (default output: <name>.img)
    ToRaw {
        dat: PathBuf,
        #[arg(short, long, value_name = "FILE")]
        out: Option<PathBuf>,
    },
    /// Raw image to new.dat(.br) + transfer.list in output/
    FromRaw {
        image: PathBuf,
        /// Partition name used for the output files [default: image name]
        #[arg(long)]
        name: Option<String>,
        /// Brotli quality 0-11: write <name>.new.dat.br instead of .new.dat
        #[arg(long, value_name = "0-11")]
        brotli: Option<u32>,
        /// transfer list version 1-4
        #[arg(long, default_value_t = 4)]
        version: u32,
    },
}

#[derive(Subcommand)]
enum ZstdCmd {
    /// Compress a file into output/<name>.zst
    Compress {
        file: PathBuf,
        /// Accepted for compatibility; not used yet (the encoder runs at one fixed speed)
        #[arg(long)]
        level: Option<i32>,
    },
    /// Decompress a .zst file into output/
    Decompress { file: PathBuf },
}

fn run(cli: Cli) -> io::Result<()> {
    let dir = match cli.workspace {
        Some(d) => d,
        None => default_workspace()?,
    };
    let ctx = Ctx { ws: Workspace::open(dir)?, spec: cli.project };
    match cli.cmd {
        Cmd::Project { action } => match action {
            ProjectCmd::New { name } => c::project_new(&ctx, &name),
            ProjectCmd::Open { name } => c::project_open(&ctx, &name),
            ProjectCmd::List => c::project_list(&ctx),
            ProjectCmd::Delete { name } => c::project_delete(&ctx, &name),
            ProjectCmd::Clean => c::project_clean(&ctx),
        },
        Cmd::Payload { action } => match action {
            PayloadCmd::List { file } => c::payload_list(&ctx, &file),
            PayloadCmd::Extract { file, only, threads, verify } => {
                c::payload_extract(&ctx, &file, only, threads, verify)
            }
        },
        Cmd::Super { action } => match action {
            SuperCmd::List { image } => c::super_list(&ctx, &image),
            SuperCmd::Unpack { image, only } => c::super_unpack(&ctx, &image, only),
            SuperCmd::Repack { partitions } => c::super_repack(&ctx, partitions),
        },
        Cmd::Boot { action } => match action {
            BootCmd::Unpack { image } => c::boot_unpack(&ctx, &image),
            BootCmd::Repack { dir } => c::boot_repack(&ctx, &dir),
        },
        Cmd::Unpack { image } => c::unpack_image(&ctx, &image),
        Cmd::Sparse { action } => match action {
            SparseCmd::ToRaw { input, out } => c::sparse_to_raw(&ctx, &input, out.as_deref()),
            SparseCmd::ToSparse { input, out } => c::sparse_to_sparse(&ctx, &input, out.as_deref()),
        },
        Cmd::Chunks { action } => match action {
            ChunksCmd::Merge { files, out } => c::chunks_merge(&ctx, &files, out.as_deref()),
            ChunksCmd::Split { image, chunk_mib } => c::chunks_split(&ctx, &image, chunk_mib),
        },
        Cmd::Sdat { action } => match action {
            SdatCmd::ToRaw { dat, out } => c::sdat_to_raw(&ctx, &dat, out.as_deref()),
            SdatCmd::FromRaw { image, name, brotli, version } => {
                c::sdat_from_raw(&ctx, &image, name, brotli, version)
            }
        },
        Cmd::Zstd { action } => match action {
            ZstdCmd::Compress { file, level } => c::zstd_compress(&ctx, &file, level),
            ZstdCmd::Decompress { file } => c::zstd_decompress(&ctx, &file),
        },
        Cmd::Info { image } => c::info(&ctx, &image),
    }
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(if e.kind() == ErrorKind::Unsupported { 2 } else { 1 })
        }
    }
}
