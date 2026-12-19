// Copyright (C) 2026, Ferrosa, Inc.
// SPDX-License-Identifier: Apache-2.0

use super::*;
#[derive(Args)]
pub(super) struct Report {
    #[arg(long)]
    source: PathBuf,
    #[arg(long)]
    sql: PathBuf,
    #[arg(long)]
    regress: PathBuf,
    #[arg(long)]
    out: PathBuf,
    #[arg(long)]
    label: String,
    #[arg(long)]
    sql_time: Option<PathBuf>,
    #[arg(long)]
    regress_time: Option<PathBuf>,
    #[arg(long)]
    postgres: Option<PathBuf>,
}
fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
fn row(w: &mut impl Write, tag: &str, cells: &[&str]) -> Result<()> {
    write!(w, "<tr>")?;
    for value in cells {
        write!(w, "<{tag}>{}</{tag}>", esc(value))?;
    }
    writeln!(w, "</tr>")?;
    Ok(())
}
fn table(w: &mut impl Write, title: &str, labels: &[&str]) -> Result<()> {
    writeln!(w, "<h2>{title}</h2><table><thead>")?;
    row(w, "th", labels)?;
    writeln!(w, "</thead><tbody>")?;
    Ok(())
}
fn val(v: &V) -> String {
    if v.is_null() {
        "—".into()
    } else {
        v.as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| v.to_string())
    }
}
fn latency(w: &mut impl Write, dir: &Path, file: &str, title: &str) -> Result<()> {
    table(
        w,
        title,
        &[
            "Case",
            "Feature or query",
            "Verdict",
            "Reference median (ns)",
            "Target median (ns)",
            "Target / reference",
            "Reason",
        ],
    )?;
    for r in records(&dir.join(file))? {
        let v = r?;
        row(
            w,
            "td",
            &[
                text(&v, "id")?,
                &val(&v["feature"]),
                text(&v, "verdict")?,
                &val(&v["reference_median_ns"]),
                &val(&v["target_median_ns"]),
                &val(&v["ratio"]),
                &val(&v["reason"]),
            ],
        )?;
    }
    writeln!(w, "</tbody></table>")?;
    Ok(())
}
pub(super) fn write(a: Report) -> Result<()> {
    check(&a.source, true)?;
    let labels: V =
        serde_yaml::from_reader(File::open(a.source.join("standards/2016/features.yml"))?)?;
    let tests = cases(&a.source)?
        .into_iter()
        .map(|c| Ok((text(&c, "id")?.to_owned(), c)))
        .collect::<Result<BTreeMap<_, _>>>()?;
    let sql = records(&a.sql.join("diff.jsonl"))?.collect::<Result<Vec<_>>>()?;
    let scripts = records(&a.regress.join("diff.jsonl"))?.collect::<Result<Vec<_>>>()?;
    ensure!(
        sql.len() == 743 && scripts.len() == 245,
        "incomplete comparisons"
    );
    let mut groups = BTreeMap::new();
    for v in &sql {
        let status = text(v, "status")?;
        if !matches!(status, "match" | "same_error") {
            *groups
                .entry((text(v, "feature")?, status))
                .or_insert(0usize) += 1;
        }
    }
    let mut w = BufWriter::new(File::create(a.out)?);
    writeln!(
        w,
        r#"<!doctype html><meta charset="utf-8"><title>SQL comparison</title>
 <style>body{{font:15px system-ui;margin:2em;color:#192e41}}table{{border-collapse:collapse;width:100%}}td,th{{padding:.5em;border-bottom:1px solid #ddd;text-align:left}}pre,td{{white-space:pre-wrap;overflow-wrap:anywhere}}th{{background:#edf3f7;position:sticky;top:0}}</style>
 <h1>{}</h1><p>Slow means more than 20% above the reference median. Unscored cases have missing timing or unresolved differences.</p>
 <label>Filter <input type="search" oninput="for(const r of document.querySelectorAll('tbody tr'))r.hidden=!r.textContent.toLowerCase().includes(this.value.toLowerCase())"></label>"#,
        esc(&a.label)
    )?;
    table(
        &mut w,
        "SQLTest differences",
        &["Feature", "Status", "Count"],
    )?;
    for ((key, status), n) in groups {
        row(&mut w, "td", &[key, status, &n.to_string()])?;
    }
    writeln!(w, "</tbody></table>")?;
    if let Some(d) = a.sql_time {
        latency(&mut w, &d, "latency.jsonl", "SQLTest latency")?;
    }
    if let Some(d) = a.regress_time {
        let p = a
            .postgres
            .context("--postgres required for regression timing")?;
        check(&p, false)?;
        latency(&mut w, &d, "latency.jsonl", "Regression latency")?;
        latency(&mut w, &d, "selects.jsonl", "Shared SELECT diagnostics")?;
        writeln!(
            w,
            "<details><summary>PostgreSQL license</summary><pre>{}</pre></details>",
            esc(&fs::read_to_string(p.join("COPYRIGHT"))?)
        )?;
    }
    table(
        &mut w,
        "Regression scripts in order",
        &[
            "Script",
            "Status",
            "Differing error lines",
            "First SQLSTATE difference",
            "Client exits",
        ],
    )?;
    for v in scripts {
        row(
            &mut w,
            "td",
            &[
                text(&v, "id")?,
                text(&v, "status")?,
                &v["changes"]
                    .as_array()
                    .map_or("—".into(), |x| x.len().to_string()),
                &val(&v["changes"][0]),
                &format!("{} / {}", v["reference_exit"], v["target_exit"]),
            ],
        )?;
    }
    writeln!(w, "</tbody></table>")?;
    table(
        &mut w,
        "SQLTest cases",
        &[
            "Case",
            "Feature",
            "Status",
            "Reference",
            "Target",
            "Statements",
        ],
    )?;
    for v in sql {
        let id = text(&v, "id")?;
        let c = tests.get(id).context("unknown case")?;
        let k = text(c, "feature")?;
        let label = labels
            .as_object()
            .context("feature catalog")?
            .values()
            .find_map(|g| g[k].as_str())
            .unwrap_or(k);
        row(
            &mut w,
            "td",
            &[
                id,
                label,
                text(&v, "status")?,
                &val(&v["reference"]),
                &val(&v["target"]),
                &statements(c)?.join("; "),
            ],
        )?;
    }
    writeln!(
        w,
        "</tbody></table><details><summary>SQLTest license</summary><pre>{}</pre></details>",
        esc(&fs::read_to_string(a.source.join("LICENSE"))?)
    )?;
    w.flush()?;
    Ok(())
}
