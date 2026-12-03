use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::ExitCode,
    sync::atomic::{AtomicU64, Ordering},
};

use clap::{Parser, Subcommand, ValueEnum, error::ErrorKind};
use semantic_merge::{MAX_INPUT_BYTES, MergeError, arena::Dialect, merger::merge};

const CONFIG: &str = r#"# .gitattributes
*.ts merge=semantic-merge
*.tsx merge=semantic-merge

# .git/config
[merge "semantic-merge"]
    name = TypeScript CST three-way merge
    driver = semantic-merge merge %O %A %B --path=%P
"#;

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Merge three versions of a file and write the result to ours by default
    Merge {
        base: PathBuf,
        ours: PathBuf,
        theirs: PathBuf,

        #[arg(long, value_name = "PATH")]
        output: Option<PathBuf>,

        /// Emit a JSON array of conflicts on stdout
        #[arg(long)]
        json_conflicts: bool,

        /// Original Git path (pass %P so temporary files can use the TSX grammar)
        #[arg(long, value_name = "PATH")]
        path: Option<PathBuf>,

        /// Override the grammar inferred from the original path
        #[arg(long)]
        dialect: Option<Grammar>,
    },

    /// Print the .gitattributes and repository Git config snippets
    Init,
}

#[derive(Clone, Copy, ValueEnum)]
enum Grammar {
    Ts,
    Tsx,
}

impl Grammar {
    fn infer(path: &Path) -> Self {
        if path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("tsx"))
        {
            Self::Tsx
        } else {
            Self::Ts
        }
    }
}

impl From<Grammar> for Dialect {
    fn from(grammar: Grammar) -> Self {
        match grammar {
            Grammar::Ts => Self::TypeScript,
            Grammar::Tsx => Self::Tsx,
        }
    }
}

#[derive(Debug, thiserror::Error)]
enum CliError {
    #[error("could not {operation} {path}: {source}")]
    File {
        operation: &'static str,
        path: PathBuf,
        source: io::Error,
    },
    #[error("could not write stdout: {0}")]
    Stdout(#[from] io::Error),
    #[error("could not encode conflict report: {0}")]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Merge(#[from] MergeError),
}

pub fn run() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => {
            let display = matches!(
                error.kind(),
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion
            );
            let _ = error.print();
            return ExitCode::from(if display { 0 } else { 129 });
        }
    };
    match execute(cli) {
        Ok(conflicted) => ExitCode::from(u8::from(conflicted)),
        Err(error) => {
            eprintln!("semantic-merge: {error}");
            // Git reserves statuses above 128 for merge driver failures.
            ExitCode::from(129)
        }
    }
}

fn execute(cli: Cli) -> Result<bool, CliError> {
    let mut stdout = io::stdout().lock();
    match cli.command {
        Command::Init => {
            stdout.write_all(CONFIG.as_bytes())?;
            stdout.flush()?;
            Ok(false)
        }
        Command::Merge {
            base,
            ours,
            theirs,
            output,
            json_conflicts,
            path,
            dialect,
        } => {
            let grammar =
                dialect.unwrap_or_else(|| Grammar::infer(path.as_deref().unwrap_or(&ours)));
            let result = merge(
                &read(&base)?,
                &read(&ours)?,
                &read(&theirs)?,
                grammar.into(),
            )?;
            let json = json_conflicts
                .then(|| serde_json::to_vec(&result.conflicts))
                .transpose()?;
            let destination = output.as_deref().unwrap_or(&ours);
            write_atomic(destination, &result.output).map_err(|source| CliError::File {
                operation: "write",
                path: destination.to_owned(),
                source,
            })?;
            if let Some(json) = json {
                stdout.write_all(&json)?;
                stdout.write_all(b"\n")?;
                stdout.flush()?;
            }
            Ok(!result.conflicts.is_empty())
        }
    }
}

fn read(path: &Path) -> Result<Vec<u8>, CliError> {
    let map_error = |source| CliError::File {
        operation: "read",
        path: path.to_owned(),
        source,
    };
    let metadata = fs::metadata(path).map_err(map_error)?;
    if !metadata.is_file() {
        return Err(map_error(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a regular input file",
        )));
    }
    if metadata.len() > MAX_INPUT_BYTES as u64 {
        return Err(map_error(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("file exceeds the {MAX_INPUT_BYTES}-byte input limit"),
        )));
    }
    let mut contents = Vec::with_capacity(metadata.len() as usize);
    File::open(path)
        .map_err(map_error)?
        .take((MAX_INPUT_BYTES + 1) as u64)
        .read_to_end(&mut contents)
        .map_err(map_error)?;
    Ok(contents)
}

static TEMP_ID: AtomicU64 = AtomicU64::new(0);

fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let directory = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let permissions = match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => Some(metadata.permissions()),
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected a regular output file",
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    let (mut file, temporary) = create_temporary(directory)?;
    let written = (|| {
        file.write_all(bytes)?;
        if let Some(permissions) = permissions {
            file.set_permissions(permissions)?;
        }
        file.sync_all()?;
        Ok::<_, io::Error>(())
    })();
    drop(file);
    let result = written.and_then(|()| fs::rename(&temporary, path));
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

fn create_temporary(directory: &Path) -> io::Result<(File, PathBuf)> {
    for _ in 0..32 {
        let id = TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let path = directory.join(format!(".semantic-merge-{}-{id}.tmp", std::process::id()));
        match File::create_new(&path) {
            Ok(file) => return Ok((file, path)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not allocate a temporary output file",
    ))
}
