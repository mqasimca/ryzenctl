use crate::cli::Format;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    error::Error,
    io::{self, Write},
};

pub fn filter<'a>(mut data: &'a Value, path: &str) -> Result<&'a Value, String> {
    if path.starts_with('/') {
        return data
            .pointer(path)
            .ok_or_else(|| format!("unknown field {path}"));
    }
    for key in path.split('.') {
        data = match data {
            Value::Array(items) => key.parse::<usize>().ok().and_then(|i| items.get(i)),
            _ => data.get(key),
        }
        .ok_or_else(|| format!("unknown field {path}"))?;
    }
    Ok(data)
}

fn leaf(v: &Value) -> String {
    match v {
        Value::Null => "unavailable".into(),
        Value::String(s) => s
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect(),
        _ => v.to_string(),
    }
}

fn rows(data: &Value) -> Vec<(String, &Value)> {
    match data {
        Value::Object(map) => {
            let mut rows: Vec<_> = map.iter().map(|(k, v)| (k.clone(), v)).collect();
            rows.sort_by_key(|(k, _)| k.parse::<usize>().ok());
            rows
        }
        Value::Array(a) => a
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v))
            .collect(),
        _ => vec![],
    }
}

fn render(w: &mut impl Write, v: &Value, indent: usize, compact: bool) -> io::Result<()> {
    let pad = " ".repeat(indent);
    let children = rows(v);
    if children.is_empty() {
        return writeln!(w, "{pad}{}", leaf(v));
    }
    for (key, item) in children {
        let key = key.replace(char::is_control, " ");
        if item.is_object() || item.is_array() {
            if item
                .as_array()
                .is_some_and(|a| a.iter().all(|x| !x.is_array() && !x.is_object()))
            {
                writeln!(w, "{pad}{key:<24} {}", leaf(item))?;
            } else {
                writeln!(w, "{pad}[{key}]")?;
                render(w, item, indent + 2, compact)?;
            }
        } else if compact {
            writeln!(w, "{pad}{key}={}", leaf(item))?
        } else {
            writeln!(w, "{pad}{key:<24} {}", leaf(item))?
        }
    }
    Ok(())
}

fn flatten<'a>(v: &'a Value, prefix: &str, out: &mut BTreeMap<String, &'a Value>) {
    let children = rows(v);
    if children.is_empty() {
        out.insert(prefix.to_string(), v);
        return;
    }
    for (key, item) in children {
        let path = if prefix.is_empty() {
            key
        } else {
            format!("{prefix}.{key}")
        };
        flatten(item, &path, out);
    }
}

// csv wraps errors raised while draining its internal buffer. Preserve the
// I/O kind so a closed downstream reader is handled just like text and JSON.
fn csv_error(error: csv::Error) -> Box<dyn Error> {
    if matches!(error.kind(), csv::ErrorKind::Io(e) if e.kind() == io::ErrorKind::BrokenPipe) {
        return io::Error::from(io::ErrorKind::BrokenPipe).into();
    }
    error.into()
}

pub fn emit(
    w: &mut impl Write,
    v: &Value,
    format: Format,
    compact: bool,
    sample: u64,
) -> Result<(), Box<dyn Error>> {
    match format {
        Format::Json if compact => writeln!(w, "{}", serde_json::to_string(v)?)?,
        Format::Json => writeln!(w, "{}", serde_json::to_string_pretty(v)?)?,
        Format::Text => render(w, v, 0, compact)?,
        Format::Csv => {
            let mut csv = csv::Writer::from_writer(w);
            if sample == 1 {
                csv.write_record(["sample", "field", "value"])
                    .map_err(csv_error)?;
            }
            let mut map = BTreeMap::new();
            flatten(v, "", &mut map);
            for (key, value) in map {
                csv.write_record([sample.to_string(), key, leaf(value)])
                    .map_err(csv_error)?;
            }
            csv.flush()?;
        }
    }
    Ok(())
}

#[derive(Default)]
pub struct Statistics(BTreeMap<String, Summary>);
#[derive(serde::Serialize)]
struct Summary {
    samples: u64,
    min: f64,
    mean: f64,
    max: f64,
}
impl Statistics {
    pub fn push(&mut self, value: Value) -> Value {
        let mut flat = BTreeMap::new();
        flatten(&value, "", &mut flat);
        for (path, raw) in flat {
            if let Some(n) = raw.as_f64()
                && n.is_finite()
            {
                let row = self
                    .0
                    .entry(if path.is_empty() {
                        "value".into()
                    } else {
                        path
                    })
                    .or_insert(Summary {
                        samples: 0,
                        min: n,
                        max: n,
                        mean: n,
                    });
                row.samples += 1;
                row.min = row.min.min(n);
                row.max = row.max.max(n);
                row.mean += (n - row.mean) / row.samples as f64;
            }
        }
        serde_json::json!({"current":value,"statistics":self.0})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn select_fields() -> Result<(), String> {
        let j = json!({"a":[1,2],"b.c":3});
        assert_eq!(filter(&j, "a.1")?, 2);
        assert_eq!(filter(&j, "/b.c")?, 3);
        assert!(filter(&j, "a.2").is_err());
        Ok(())
    }
    #[test]
    fn ignores_numeric_strings() {
        let mut stats = Statistics::default();
        stats.push(json!({"t":1,"bios":"2604"}));
        let r = stats.push(json!({"t":5,"bios":"2604"}));
        assert_eq!(r["statistics"]["t"]["mean"], 3.);
        assert!(r["statistics"].get("bios").is_none());
    }
    #[test]
    fn csv_buffer_preserves_closed_pipe() -> Result<(), Box<dyn Error>> {
        let (reader, mut writer) = io::pipe()?;
        drop(reader);
        let result = emit(
            &mut writer,
            &json!({"long":"x".repeat(32768)}),
            Format::Csv,
            false,
            1,
        );
        assert!(
            matches!(result, Err(e) if e.downcast_ref::<io::Error>().is_some_and(|e| e.kind()==io::ErrorKind::BrokenPipe))
        );
        Ok(())
    }

    #[test]
    fn csv_escaping() -> Result<(), Box<dyn Error>> {
        let mut bytes = vec![];
        for n in 1..=2 {
            emit(&mut bytes, &json!({"foo":"x,y"}), Format::Csv, false, n)?;
        }
        assert_eq!(
            String::from_utf8(bytes)?,
            "sample,field,value\n1,foo,\"x,y\"\n2,foo,\"x,y\"\n"
        );
        Ok(())
    }
}
