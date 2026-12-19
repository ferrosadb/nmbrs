// Copyright (C) 2026, Ferrosa, Inc.
// SPDX-License-Identifier: Apache-2.0

use anyhow::{Context, Result, ensure};
use clap::{Args, Parser, Subcommand};
use serde_json::{Value as V, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{BufRead, BufReader, BufWriter, Write},
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
};
mod compare;
mod report;
mod run;
#[cfg(test)]
mod tests;

const SQL: &str = "1951ddffaef7943c4efd68926a1e7b90b746eca9";
const PG: &str = "0052a0b245d5c15a5d68dbd112ef860718ae78f9";

#[derive(Parser)]
struct Cli {
    #[command(subcommand)]
    command: Action,
}
#[derive(Subcommand)]
enum Action {
    Run(run::Run),
    Compare {
        reference: PathBuf,
        target: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    Latency {
        #[arg(long = "pair", num_args = 2, required = true)]
        pairs: Vec<PathBuf>,
        #[arg(long)]
        out: PathBuf,
    },
    Report(report::Report),
}
fn main() -> Result<ExitCode> {
    let code = match Cli::parse().command {
        Action::Run(r) => {
            run::execute(r)?;
            0
        }
        Action::Compare {
            reference,
            target,
            out,
        } => compare::evaluate(vec![reference, target], &out, false)?,
        Action::Latency { pairs, out } => compare::evaluate(pairs, &out, true)?,
        Action::Report(r) => {
            report::write(r)?;
            0
        }
    };
    Ok(ExitCode::from(code))
}
fn text<'a>(v: &'a V, key: &str) -> Result<&'a str> {
    v[key].as_str().with_context(|| format!("missing {key}"))
}
fn read(p: &Path) -> Result<V> {
    Ok(serde_json::from_reader(BufReader::new(File::open(p)?))?)
}
fn records(p: &Path) -> Result<impl Iterator<Item = Result<V>> + use<>> {
    Ok(BufReader::new(File::open(p)?)
        .lines()
        .map(|l| Ok(serde_json::from_str(&l?)?)))
}
fn fresh(p: &Path) -> Result<()> {
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::create_dir(p).with_context(|| format!("expected new directory {}", p.display()))?;
    Ok(())
}
fn check(root: &Path, sql: bool) -> Result<&'static str> {
    let rev = if sql { SQL } else { PG };
    let git = |args: &[&str]| -> Result<String> {
        let r = Command::new("git").current_dir(root).args(args).output()?;
        ensure!(r.status.success(), "cannot check source tree");
        Ok(String::from_utf8(r.stdout)?.trim().to_owned())
    };
    let mut args = vec!["status", "--porcelain", "--untracked-files=all", "--"];
    if sql {
        args.push("standards")
    } else {
        args.extend([
            "src/test/regress/sql",
            "src/test/regress/data",
            "src/test/regress/parallel_schedule",
        ])
    }
    ensure!(
        git(&["rev-parse", "HEAD"])? == rev && git(&args)?.is_empty(),
        "expected clean inputs at {rev}"
    );
    Ok(rev)
}
fn cases(root: &Path) -> Result<Vec<V>> {
    use serde::Deserialize;
    fn visit(dir: &Path, paths: &mut BTreeSet<PathBuf>) -> Result<()> {
        for e in fs::read_dir(dir)? {
            let e = e?;
            if e.file_type()?.is_dir() {
                visit(&e.path(), paths)?
            } else if e.file_name().to_string_lossy().ends_with(".tests.yml") {
                paths.insert(e.path());
            }
        }
        Ok(())
    }
    let mut paths = BTreeSet::new();
    visit(&root.join("standards"), &mut paths)?;
    let mut ids = BTreeSet::new();
    let mut all = Vec::new();
    for p in paths {
        for doc in serde_yaml::Deserializer::from_reader(File::open(&p)?) {
            let v = V::deserialize(doc).with_context(|| p.display().to_string())?;
            if v.is_null() {
                continue;
            }
            ensure!(
                ids.insert(text(&v, "id")?.to_owned()),
                "duplicate SQLTest id"
            );
            all.push(v);
        }
    }
    ensure!(all.len() == 743, "SQLTest inventory changed");
    Ok(all)
}
fn statements(c: &V) -> Result<Vec<&str>> {
    if let Some(sql) = c["sql"].as_str() {
        return Ok(vec![sql]);
    }
    let rows = c["sql"].as_array().context("missing sql")?;
    ensure!(!rows.is_empty(), "empty case");
    rows.iter()
        .map(|s| s.as_str().context("expected SQL string"))
        .collect()
}
