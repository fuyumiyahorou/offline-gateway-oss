use super::escape;

/// All fragments are rendered locally. Values supplied by the catalog are escaped by the caller.
pub(super) fn body(
    title: &str,
    guarantee: &str,
    per_draw: i64,
    fees: &str,
    sections: &[String],
) -> String {
    let title = escape(title);
    let details = sections.join("\n");
    format!(
        r#"<!doctype html><html lang="en"><meta charset="utf-8"><title>{title}</title>
 <style>body{{max-width:48rem;margin:auto;font:1rem system-ui}}table{{width:100%;border-collapse:collapse}}th,td{{padding:.5rem;text-align:left;border-bottom:1px solid #bbb}}</style>
 <body><h1>{title}</h1>{guarantee}<p>Unit bonus {per_draw}</p>
 <table><tr><th>Option</th><th>Cost</th><th>Quantity</th><th>Bonus</th></tr>{fees}</table>{details}</body></html>"#
    )
}
