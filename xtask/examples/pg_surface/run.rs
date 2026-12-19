// Copyright (C) 2026, Ferrosa, Inc.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use std::{net::Ipv4Addr, time::Duration};
use wait_timeout::ChildExt;

#[derive(Args)]
pub(super) struct Run {
    #[arg(value_parser=["sqltest","regress"])]
    suite: String,
    #[arg(long)]
    source: PathBuf,
    #[arg(long)]
    nmbrs: PathBuf,
    #[arg(long)]
    out: PathBuf,
    #[arg(long,default_value="127.0.0.1",value_parser=host)]
    host: Ipv4Addr,
    #[arg(long)]
    port: u16,
    #[arg(long, default_value = "postgres")]
    user: String,
    #[arg(long, default_value = "regression")]
    db: String,
    #[arg(long)]
    password_file: Option<PathBuf>,
    #[arg(long)]
    psql: Option<PathBuf>,
    #[arg(long)]
    libdir: Option<PathBuf>,
    #[arg(long, default_value = "90")]
    timeout: u32,
    #[arg(long, required = true)]
    disposable: bool,
}
pub(super) fn host(s: &str) -> Result<Ipv4Addr> {
    let addr: Ipv4Addr = s.parse()?;
    ensure!(
        addr.is_loopback() || addr.is_private(),
        "expected loopback or private IPv4"
    );
    Ok(addr)
}
pub(super) fn schedule(root: &Path) -> Result<Vec<String>> {
    let mut files = BTreeSet::new();
    for f in fs::read_dir(root.join("sql"))? {
        let p = f?.path();
        if p.extension().is_some_and(|ext| ext == "sql") {
            files.insert(
                p.file_stem()
                    .unwrap()
                    .to_str()
                    .context("invalid filename")?
                    .to_owned(),
            );
        }
    }
    let mut names = Vec::new();
    for line in fs::read_to_string(root.join("parallel_schedule"))?.lines() {
        if let Some(rest) = line.strip_prefix("test:") {
            for name in rest.split_whitespace() {
                ensure!(files.remove(name), "duplicate or missing script {name}");
                names.push(name.to_owned());
            }
        }
    }
    names.extend(files);
    Ok(names)
}
pub(super) fn steps(c: &V) -> Result<Vec<&str>> {
    let mut lines = statements(c)?;
    if !lines[0]
        .to_ascii_uppercase()
        .starts_with("START TRANSACTION")
    {
        lines.insert(0, "BEGIN");
    }
    lines.push("ROLLBACK");
    Ok(lines)
}
fn child(cmd: &mut Command, log: &Path, seconds: u64) -> Result<V> {
    let output = File::create(log)?;
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(output.try_clone()?)
        .stderr(output)
        .spawn()?;
    if let Some(status) = child.wait_timeout(Duration::from_secs(seconds))? {
        return Ok(json!(status.code().unwrap_or(-1)));
    }
    let _ = child.kill();
    child.wait()?;
    Ok(json!("timeout"))
}
type Ops = Vec<(String, V)>;
fn drive(a: &Run, params: V, ops: &Ops) -> Result<()> {
    let wl = a.out.join("surface.yaml");
    let mut w = BufWriter::new(File::create(&wl)?);
    writeln!(w, "params:")?;
    for (k, v) in params.as_object().context("invalid params")? {
        writeln!(w, "  {k}: {v}")?;
    }
    writeln!(
        w,
        "  concurrency: \"1\"\n  errors: \".*:warn,count\"\nscenarios:\n  default: [surface]\nphases:\n  surface:\n    ops:"
    )?;
    for (key, v) in ops {
        writeln!(w, "      {key}: {v}")?;
    }
    w.flush()?;
    let rc = child(
        Command::new(&a.nmbrs)
            .args(["run", &format!("workload={}", wl.display())])
            .current_dir(&a.out),
        &a.out.join("nmbrs.log"),
        3600,
    )?;
    ensure!(rc == 0, "nmbrs exit {rc}, see nmbrs.log");
    Ok(())
}
pub(super) fn checked(row: Option<Result<V>>, cycle: usize, key: &str) -> Result<V> {
    let r = row.context("missing cycle")??;
    ensure!(
        r["cycle"] == cycle && r["op"] == key,
        "wrong cycle {cycle}, expected {key}"
    );
    Ok(r)
}
fn state(r: &V) -> Option<&str> {
    if r["status"] == "ok" {
        return Some("00000");
    }
    r["error_name"]
        .as_str()?
        .strip_prefix("SqlState")
        .filter(|s| {
            s.len() == 5
                && s.bytes()
                    .all(|c| c.is_ascii_digit() || c.is_ascii_uppercase())
        })
}
fn sqltest(a: &Run) -> Result<()> {
    let tests = cases(&a.source)?;
    let mut ops = vec![];
    for c in &tests {
        for (i, s) in steps(c)?.iter().enumerate() {
            ops.push((
                format!("{}__{i}", text(c, "id")?),
                json!({"simple":s,"record_rows":true}),
            ));
        }
    }
    let record = a.out.join("results.jsonl");
    let mut params = json!({"adapter":"pg","host":a.host.to_string(),"port":a.port.to_string(),"username":a.user,"dbname":a.db,"connections":"1","request_timeout":"12s","results_file":record});
    if let Some(p) = &a.password_file {
        params["password_file"] = json!(p);
    }
    drive(a, params, &ops)?;
    let mut rows = records(&record)?;
    let mut w = BufWriter::new(File::create(a.out.join("cases.jsonl"))?);
    let mut cycle = 0;
    for c in tests {
        let lines = steps(&c)?;
        let first = usize::from(lines[0] == "BEGIN");
        let last = lines.len() - 1;
        let mut answers = Vec::new();
        let mut valid = true;
        let mut elapsed = 0;
        for i in 0..=last {
            let mut r = checked(rows.next(), cycle, &ops[cycle].0)?;
            cycle += 1;
            valid &= if i < first || i == last {
                state(&r) == Some("00000")
            } else {
                state(&r).is_some()
            };
            if (first..last).contains(&i) {
                elapsed += elapsed_ns(&r)?;
            }
            if i < last && answers.last().is_none_or(|r: &V| r["status"] == "ok") {
                for k in ["elapsed_ns", "start_unix_ns", "cycle", "message"] {
                    r.as_object_mut().unwrap().remove(k);
                }
                answers.push(r);
            }
        }
        let state = if valid {
            answers.last().and_then(state)
        } else {
            None
        };
        writeln!(
            w,
            "{}",
            json!({"id":c["id"],"feature":c["feature"],"state":state,"answers":answers,"elapsed_ns":elapsed,"samples":last-first})
        )?;
    }
    ensure!(rows.next().is_none(), "extra cycles");
    w.flush()?;
    Ok(())
}
fn script(a: &Run, name: &str) -> Result<V> {
    let src = a.source.join("src/test/regress");
    let log = a.out.join(format!("{name}.out"));
    let psql = a.psql.as_ref().context("regress requires --psql")?;
    let mut cmd = Command::new(psql);
    cmd.current_dir(&a.out)
        .env_clear()
        .env(
            "PATH",
            format!(
                "{}:/usr/bin:/bin",
                psql.parent().context("bad psql")?.display()
            ),
        )
        .env("HOME", &a.out)
        .env("LC_ALL", "C")
        .env("PGHOST", a.host.to_string())
        .env("PGPORT", a.port.to_string())
        .env("PGUSER", &a.user)
        .env("PGDATABASE", &a.db)
        .env("PGSSLMODE", "disable")
        .env("PGAPPNAME", format!("pg_regress/{name}"))
        .env("PGCONNECT_TIMEOUT", "4")
        .env("PGTZ", "America/Los_Angeles")
        .env("PGDATESTYLE", "Postgres, MDY")
        .env("PGOPTIONS", "-c intervalstyle=postgres_verbose")
        .env("PG_ABS_SRCDIR", &src)
        .env("PG_ABS_BUILDDIR", &a.out)
        .env("PG_LIBDIR", a.libdir.as_ref().unwrap_or(&src))
        .env(
            "PG_DLSUFFIX",
            if cfg!(target_os = "macos") {
                ".dylib"
            } else {
                ".so"
            },
        );
    if let Some(p) = &a.password_file {
        cmd.env(
            "PGPASSWORD",
            fs::read_to_string(p)?.trim_end_matches(['\r', '\n']),
        );
    }
    cmd.args([
        "-X",
        "-a",
        "-q",
        "-w",
        "-v",
        "HIDE_TABLEAM=on",
        "-v",
        "HIDE_TOAST_COMPRESSION=on",
        "-v",
        "VERBOSITY=sqlstate",
        "-c",
        r"\timing on",
        "-f",
    ])
    .arg(src.join("sql").join(format!("{name}.sql")));
    let exit = child(&mut cmd, &log, u64::from(a.timeout))?;
    let mut elapsed = 0;
    let mut samples = 0;
    for line in BufReader::new(File::open(&log)?).split(b'\n') {
        if let Some(ns) = compare::time_ns(&line?) {
            elapsed += ns;
            samples += 1;
        }
    }
    Ok(
        json!({"id":name,"exit":exit,"elapsed_ns":elapsed,"samples":samples,"bytes":log.metadata()?.len()}),
    )
}
fn regress(a: Run) -> Result<()> {
    use axum::{Router, http::StatusCode, routing::post};
    use std::sync::{Arc, Mutex};
    ensure!(a.psql.is_some(), "regress requires --psql");
    let names = schedule(&a.source.join("src/test/regress"))?;
    ensure!(names.len() == 245, "PostgreSQL inventory changed");
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("{e}"))?;
    let token = bytes.iter().map(|x| format!("{x:02x}")).collect::<String>();
    let record = a.out.join("results.jsonl");
    let ops: Ops = names
        .iter()
        .map(|n| {
            (
                format!("pg__{}", n.replace(['.', '-'], "_")),
                json!({"method":"POST","uri":format!("{{endpoint}}/{n}"),"ok_status":"200"}),
            )
        })
        .collect();
    ensure!(
        ops.iter().map(|o| &o.0).collect::<BTreeSet<_>>().len() == names.len(),
        "name collision"
    );
    let queue = Arc::new(Mutex::new((
        names.into_iter(),
        File::create(a.out.join("cases.jsonl"))?,
    )));
    let a = Arc::new(a);
    let rt = tokio::runtime::Runtime::new()?;
    let listener = rt.block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))?;
    let endpoint = format!("http://{}/{token}", listener.local_addr()?);
    let worker = Arc::clone(&a);
    let pending = Arc::clone(&queue);
    // Only the next scheduled filename may run. No request body becomes SQL or a path.
    let route = post(
        move |axum::extract::Path(name): axum::extract::Path<String>| async move {
            tokio::task::spawn_blocking(move || {
                let mut q = pending
                    .lock()
                    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
                if q.0.as_slice().first() != Some(&name) {
                    return Err(StatusCode::CONFLICT);
                }
                q.0.next();
                let r = script(&worker, &name).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
                writeln!(q.1, "{r}").map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
                Ok::<_, StatusCode>(r.to_string())
            })
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        },
    );
    let app = Router::new().route(&format!("/{token}/{{name}}"), route);
    let task = rt.spawn(async move { axum::serve(listener, app).await });
    let result = drive(
        &a,
        json!({"adapter":"http","endpoint":endpoint,"record_file":record,"timeout":format!("{}s",u64::from(a.timeout)+15)}),
        &ops,
    );
    task.abort();
    result?;
    let mut rows = records(&record)?;
    for (i, (key, _)) in ops.iter().enumerate() {
        ensure!(
            checked(rows.next(), i, key)?["status"] == "ok",
            "bridge failed at {key}"
        );
    }
    ensure!(
        rows.next().is_none() && queue.lock().unwrap().0.len() == 0,
        "incomplete dispatch"
    );
    Ok(())
}
pub(super) fn execute(mut a: Run) -> Result<()> {
    ensure!(a.disposable, "requires --disposable");
    a.source = a.source.canonicalize()?;
    a.nmbrs = a.nmbrs.canonicalize()?;
    for path in [&mut a.password_file, &mut a.psql, &mut a.libdir]
        .into_iter()
        .flatten()
    {
        *path = path.canonicalize()?;
    }
    let sql = a.suite == "sqltest";
    let rev = check(&a.source, sql)?;
    fresh(&a.out)?;
    a.out = a.out.canonicalize()?;
    let path = a.out.join("run.json");
    let mut meta = json!({"revision":rev,"suite":a.suite,"host":a.host.to_string(),"port":a.port,"db":a.db,"user":a.user,"complete":false});
    fs::write(&path, meta.to_string())?;
    if sql {
        sqltest(&a)?;
    } else {
        regress(a)?;
    }
    meta["complete"] = json!(true);
    fs::write(path, meta.to_string())?;
    Ok(())
}

pub(super) fn elapsed_ns(r: &V) -> Result<u64> {
    let t = &r["elapsed_ns"];
    t.as_u64()
        .or_else(|| t.as_str()?.parse().ok())
        .context("invalid recorder timing")
}
