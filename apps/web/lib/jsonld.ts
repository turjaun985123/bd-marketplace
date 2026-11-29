/**
 * Serialize one JSON-LD block for a
 * `<script type="application/ld+json">` element rendered
 * through `dangerouslySetInnerHTML`.
 *
 * `JSON.stringify` escapes quotes and backslashes but
 * NOT `<`, `>` or `&` — a seller-controlled value (a
 * product title, a post title, a category name) holding
 * `</script>` would terminate the script element in the
 * HTML parser and inject a new one. Every JSON-LD block
 * in the app goes through this helper, which escapes
 * the three characters as JSON unicode escapes: the
 * parsed JSON is byte-identical in meaning, but the
 * text can never break out of the script element
 * (admin content remake — the blog post page's
 * BlogPosting block was the in-scope sink; the product,
 * browse and category blocks share the one root cause
 * and are fixed in the same pass).
 */
export function jsonLdHtml(value: unknown): string {
  return JSON.stringify(value)
    .replace(/</g, "\\u003c")
    .replace(/>/g, "\\u003e")
    .replace(/&/g, "\\u0026");
}
