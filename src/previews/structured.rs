use super::html::{document, escape};
use serde_yaml::Value;
use std::fmt::Write as _;

const MAX_NODES: usize = 16_000;

fn label(key: &Value) -> String {
    if let Value::String(key) = key {
        key.clone()
    } else {
        serde_yaml::to_string(key).unwrap_or_default().trim().into()
    }
}

fn tree(value: &Value, key: &str, depth: usize, budget: &mut usize, out: &mut String) {
    if *budget == 0 || depth > 60 {
        return;
    }
    *budget -= 1;
    let key = escape(key);
    let open = if depth < 2 { " open" } else { "" };
    match value {
        Value::Mapping(items) => {
            let _ = write!(
                out,
                "<details{open}><summary><b>{key}</b> · {} keys</summary><div class=children>",
                items.len()
            );
            for (key, item) in items.iter().take(*budget) {
                if *budget == 0 {
                    break;
                }
                tree(item, &label(key), depth + 1, budget, out);
            }
            out.push_str("</div></details>");
        }
        Value::Sequence(items) => {
            let _ = write!(
                out,
                "<details{open}><summary><b>{key}</b> · {} items</summary><div class=children>",
                items.len()
            );
            for (index, item) in items.iter().take(*budget).enumerate() {
                if *budget == 0 {
                    break;
                }
                tree(item, &index.to_string(), depth + 1, budget, out);
            }
            out.push_str("</div></details>");
        }
        Value::Tagged(item) => tree(&item.value, &key, depth, budget, out),
        value => {
            let display = if let Value::String(text) = value {
                serde_json::to_string(text).unwrap_or_default()
            } else {
                serde_yaml::to_string(value).unwrap_or_default()
            };
            let _ = write!(
                out,
                "<div class=value><b>{key}</b> <code>{}</code></div>",
                escape(display.trim_end())
            );
        }
    }
}

pub fn data_tree(input: &str, yaml: bool) -> Result<String, String> {
    let value = if yaml {
        serde_yaml::from_str(input).map_err(|error| error.to_string())?
    } else {
        let json: serde_json::Value =
            serde_json::from_str(input).map_err(|error| error.to_string())?;
        serde_yaml::to_value(json).map_err(|error| error.to_string())?
    };
    let mut output = "<style>.children{padding-inline-start:1.1em;border-inline-start:1px solid #8885}.value{white-space:pre-wrap}</style>".to_owned();
    let mut budget = MAX_NODES;
    tree(&value, "$", 0, &mut budget, &mut output);
    if budget == 0 {
        let _ = write!(output, "<p>Showing the first {MAX_NODES} items.</p>");
    }
    Ok(document(&output))
}

pub fn table(input: &str) -> Result<String, String> {
    let mut csv = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .from_reader(input.as_bytes());
    let mut records = csv.records();
    let mut output = String::from("<table>");
    let mut budget = MAX_NODES;
    for (index, record) in records.by_ref().enumerate() {
        let row = record.map_err(|error| error.to_string())?;
        if index == 0 {
            output.push_str("<thead><tr>");
        } else if index == 1 {
            output.push_str("<tbody><tr>");
        } else {
            output.push_str("<tr>");
        }
        let tag = if index == 0 { "th" } else { "td" };
        for value in row.iter().take(budget) {
            let _ = write!(output, "<{tag}>{}</{tag}>", escape(value));
        }
        output.push_str(if index == 0 { "</tr></thead>" } else { "</tr>" });
        budget = budget.saturating_sub(row.len());
        if budget == 0 {
            break;
        }
    }
    output.push_str("</table>");
    if budget == 0 {
        let _ = write!(output, "<p>Showing the first {MAX_NODES} cells.</p>");
    } else if budget == MAX_NODES {
        output.push_str("<p>No rows</p>");
    }
    Ok(document(&output))
}

#[cfg(test)]
mod tests {
    use super::{data_tree, table};

    #[test]
    fn csv_has_escaped_headings_and_preserves_quoted_values() {
        let result = table("Name,Value\n日本,\"some, <text>\"\n").unwrap();
        assert!(result.contains("<th>Value</th>"));
        assert!(result.contains("<td>日本</td><td>some, &lt;text&gt;</td>"));
    }

    #[test]
    fn structures_include_nested_yaml_and_json_values() {
        let yaml = data_tree("parent:\n  - 子ども\n  - true", true).unwrap();
        assert!(yaml.contains("<summary><b>parent</b> · 2 items</summary>"));
        assert!(yaml.contains("<code>&quot;子ども&quot;</code>"));
        let json = data_tree(r#"{"parent":{"child":null}}"#, false).unwrap();
        assert!(json.contains("<b>child</b> <code>null</code>"));
    }
}
