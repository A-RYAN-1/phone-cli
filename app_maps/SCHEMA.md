# App Map JSON schema (`app-map.json` v1)

This document defines the canonical `app-map.json` v1 contract shared by `phone-cli`, `@lusor/local`, and `browseapps.sh`.

## File layout

Community app maps live under `app_maps/<slug>/app-map.json` in `github.com/lusor-ai/phone-cli`. Use lowercase kebab-case directory slugs such as `android-settings` or `ios-settings`.

## Top-level object

| Field | Type | Required | Description |
| --- | --- | --- | --- |
| `schemaVersion` | integer | Yes (omitted defaults to `1` on read) | Schema version. Must be `1`. |
| `app` | string | No | Primary Android package name or iOS bundle identifier for the mapped app. |
| `platform` | `"android" \| "ios"` | Yes | Mobile platform the map was recorded on. |
| `sanitized` | boolean | Yes for strict maps (defaults to `false` on read) | Set to `true` by `phone map sanitize`. Strict validation requires `true`. |
| `session_id` | string | No (forbidden in shared maps) | Recording session ID accepted on read from `@lusor/local` payloads and stripped by `phone map sanitize`. |
| `screens` | `AppMapScreen[]` | Yes (non-empty) | Unique screen nodes visited in the app. |
| `edges` | `AppMapEdge[]` | Yes | Directed transitions observed between screens. |

## `AppMapScreen` object

| Field | Type | Required | Description |
| --- | --- | --- | --- |
| `key` | string | Yes | Unique deterministic screen key (`"k"` + first 32 lowercase hex chars of `SHA-256(JSON.stringify([app, title, layout]))`). |
| `app` | string | Yes | Android package name or iOS bundle identifier active on this screen. |
| `title` | string | Yes | Normalized human-readable screen heading or title (up to 80 characters). |
| `layout` | string | Yes | Structural layout signature for the screen. |
| `controls` | `string[]` | Yes | Deduplicated interactive control labels visible on this screen (up to 40 labels, each up to 80 characters). |

### Deterministic `key` formula

Screen keys are byte-for-byte identical between Rust (`phone-cli`) and TypeScript (`@lusor/local`):

```text
key = "k" + hex(sha256(utf8(JSON.stringify([app, title, layout])))).slice(0, 32)
```

`phone map sanitize` recomputes every screen key after redacting text fields, merges any screens that collapse to the same key, and remaps all edge `from` and `to` references cleanly.

## `AppMapEdge` object

| Field | Type | Required | Description |
| --- | --- | --- | --- |
| `from` | string | Yes | Source screen `key`. Must exist in `screens`. |
| `app` | string | Yes | App identifier in which the action executed. |
| `action` | `AppMapAction` | Yes | Action taken to transition from `from` to `to`. |
| `to` | string | Yes | Destination screen `key`. Must exist in `screens`. |
| `count` | integer | Yes (defaults to `1` on read) | Observed traversal count for this edge. |

### `AppMapAction` object

| Field | Type | Required | Description |
| --- | --- | --- | --- |
| `verb` | string | Yes | Action verb such as `"tap"`, `"step"`, `"type"`, `"swipe"`, `"key"`, `"back"`, or `"open_app"`. |
| `kind` | `"label" \| "text" \| "desc" \| "res" \| "describe" \| "point"` | Yes | Selector kind used for the action. Strict maps forbid `"point"`. |
| `value` | string | Yes | Semantic label, resource ID, or value (empty string only on unsanitized `"point"` edges). |

## Route resolution semantics (`phone map route`)

`phone map route` implements the same shortest-path BFS rules as `resolveMapRoute` in `@lusor/local`:

1. Normalize labels and screen titles with NFKC-compatible folding, collapse runs of whitespace, hyphens, and underscores to a single space, trim, and lowercase.
2. Include only screens matching the target `app`, joining screens by normalized `(app, title)` when titled or by `key` when untitled.
3. Include only edges where `action.verb` is `"tap"` or `"step"` and `action.kind` is `"label"`, `"text"`, or `"desc"`.
4. Ignore self-loops (`from == to`) and back controls (`"navigate up"`, `"back"`, and the app identifier or its trailing segment).
5. Order outgoing edges deterministically by `count` descending, then `label` ascending.
6. Run shortest-path BFS up to `maxDepth <= 8` starting from `--from-title` when a route exists from that screen, or from root screens with no incoming route edges.

## Sanitization and strict validation

`phone map sanitize` performs the following scrub before marking `sanitized: true`:

- Strips `session_id`.
- Redacts emails (`[redacted-email]`), phone numbers (`[redacted-phone]`), JWTs, bearer tokens, and API keys (`[redacted-secret]`), and 13-19 digit card-like runs (`[redacted-number]`).
- Drops raw coordinate-only `point` edges by default so only semantic routes remain.
- Recomputes every screen `key` and remaps all edge `from` and `to` references.

`phone map validate <path> --strict` fails with a non-zero exit code when any of these checks fail:

- Invalid JSON or `schemaVersion != 1`.
- `platform` is not `"android"` or `"ios"`.
- `screens` is empty, or any screen `key` is empty or duplicated.
- Any edge `from` or `to` does not match a screen `key`, or has an unknown `action.kind`.
- `session_id` is present, or any screen or edge field matches email, phone, card-like number, JWT, bearer token, or API key patterns.
- `sanitized` is not `true` (`--strict`).
- Any edge uses `action.kind == "point"` (`--strict`).

## Example

```json
{
  "schemaVersion": 1,
  "app": "com.android.settings",
  "platform": "android",
  "sanitized": true,
  "screens": [
    {
      "key": "k74cb110bc2c8550a206dc353328ada36",
      "app": "com.android.settings",
      "title": "Settings",
      "layout": "button,input,text|search_action_bar,title",
      "controls": ["Search settings", "Network & internet"]
    }
  ],
  "edges": []
}
```
