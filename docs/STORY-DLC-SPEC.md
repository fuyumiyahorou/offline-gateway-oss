# Story DLC v1

A pack is data for the offline gateway's bundled web client. The gateway
publishes a separate projected view for that client. The native bootstrap,
reward engine and asset index stay independent. The web script format and
battle controls are specific to this client. No device or native renderer
is required.

## Build and mount

From the workspace root run

```sh
cargo run --offline --release -p story-dlc -- examples/demo-branching-story dlc
```

The compiler validates the graph and media, stages output under the output
root and renames the directory on success. Use a new destination for a
rebuild. Keep private input and output outside version control.

Add these entries to the existing business section of a local config.

```toml
[business]
runtime_pack = "input"
story_mounts = ["dlc/demo-branching-story"]
story_accounts = { "1" = "<64 hex digits>" }
```

Paths resolve relative to the config file. Use a stable account identifier
per player. Generate a different random token per account, for example with
`python -c "import secrets,hashlib; t=secrets.token_hex(32); print(t,hashlib.sha256(t.encode()).hexdigest())"`.
Enter the first output in the player and store only the second in the
configuration. Rotate tokens by replacing the digest for the same account.
The operator controls this binding independently of native login. Use a
local listener or private TLS. Catalog, scripts and media are readable by
clients on the listener. Account operations require a token.

Start the configured gateway and open `/story-dlc`. Choose the pack and
enter the token. In the example, choose A, load auto-pier, choose B and
strike twice. The ending list now holds both outcomes. Three stages use
four scenes because stage two has two alternatives.

Mount changes take effect when the router is rebuilt on restart. To unplug,
remove the directory from story_mounts, restart and move the pack away.
Alternatively set enabled to false in dlc.json and restart. A listed but
missing directory fails startup with an error. With no active packs the
router returns unchanged before opening any DLC database or adding routes.
Reattaching the same pack resumes its progress.

## Adapter contract

Emit UTF-8 story.json matching [the schema](story-ir.schema.json) plus
an optional assets directory. The [example](../examples/demo-branching-story/story.json)
is a complete input. Assign stable, distinct integer IDs from 1800000000
through 1899999999 across all wars, spots, quests and scripts in all mounted
packs. Use a separate subrange per adapter. Scene names are unique within
a pack. The first scene is the unconditional entry. Every target must exist.
These cross-record checks run in the compiler and again at mount.

Use one scene per decision, transition, encounter or ending. Dialogue lines
are plain text. Map media references to flat ASCII filenames with a short
stem and a supported extension. Background and sprites use png, jpg or webp.
Bgm uses ogg, wav or mp3. Copy only referenced, locally supplied media.
Paths and links resolving outside the input root are rejected. There is no
script execution, external URL fetch or adapter code in a pack.

Each scene has exactly one exit form, either choices, goto_scene or ending_id.
A battle requires goto_scene. require_flags tests equality on all keys.
Missing keys fail. Choice guards see the current flags. On a valid departure
scene assignments run first and choice assignments second. The destination
guard sees both. A rejected transition commits nothing. Endings apply their
own assignments immediately. Boolean and signed 64-bit integer assignments
support route markers and affinity. Adapters should split conditional logic
into guarded choices and ensure at least one reachable exit in each state.
Unreachable paths and deliberate loops are allowed.

To design a new adapter, collect a shallow directory tree, a file extension
and size inventory, locale and version metadata, an anonymized scene index,
one branch with its target references, one flag test and assignment, one
ending and a media lookup example. Include an encounter reference if present.
Use placeholders for dialogue and media. Preserve IDs, encodings and relative
path relationships. The adapter performs all source-specific parsing locally.

## Pack and projection

dlc.json contains pack_id, version, title, enabled, overlay and sha256.
The compiler sets enabled to true. The digest map covers canonical story.json,
scripts/&lt;script_id&gt;.json and each assets file by relative path. SHA-256
detects changes against the manifest. It does not establish publisher identity.
Mount verifies the generated overlay, exact script bytes and all hashes.
Verified files are held in memory until restart. Budget memory for the
combined media and projected tables.

The loader reads MessagePack table records from runtime_master.sqlite in
read-only mode. It checks the primary IDs and numeric references in war,
spot, quest and script tables. Conflicts report the pack, field and ID.
Duplicate IDs or pack names abort the mount. The projected tables are

| Table | Additional rows |
| --- | --- |
| mstWar | ID, display name and entry quest |
| mstSpot | ID and parent warId |
| mstQuest | ID, spotId, scene, scriptId and script path |
| mstQuestRelease | questId, guards, choices and next scene |

GET /story-dlc/master returns the four merged tables. GET /story-dlc/catalog
lists active manifests with their individual overlays. GET /story-dlc/{pack}/scripts/{id}.json
returns dialogue, ordered choice labels, background, sprites, bgm, battle
and ending. Resolve filenames under /story-dlc/{pack}/assets/. The player
renders strings as text and displays only the choice indexes allowed by
the server. The server checks every submitted choice again.

## State and control

POST /story-dlc/{pack}/control accepts JSON with Authorization Bearer and
a token of at least 32 bytes. The token selects the account. Begin with
`{"action":"view"}`. The response includes revision, run, slots, endings,
questId, script and available zero-based choice indexes. Supply the returned
revision on every write. Example requests for independent actions follow.

```json
{"action":"choose","index":0,"revision":0}
```
```json
{"action":"load","slot":"auto-pier","revision":1}
```

Use save with a named slot, load with any existing slot, advance for an
ordinary transition and strike for a battle. Each strike removes one HP.
Only the server can settle victory at zero HP and open the next quest.
There are no native party, currency or reward operations. Unknown credentials
return 401. Stale revisions, invalid actions and incompatible saves return
409. Refresh with view before retrying.

The sole writable store is runtime.root/story-dlc/progress.sqlite. A row
per (account, pack) holds the story digest, revision, run, slots and ending
collection. SQLite immediate transactions serialize changes. Every entry
into a choice scene saves auto-&lt;scene&gt; before effects. A run contains
the current scene, remaining encounter HP, flags and completed quest IDs.
Load replaces exactly that run and increments revision. Slots and endings
survive. Named slots use 1 to 64 ASCII letters, digits, underscores or
hyphens and cannot start with auto-. An incompatible story digest blocks
reuse of that row. Keep the old pack for recovery or assign a new pack_id
for an incompatible revision. Removing the mount always leaves base play
available.
