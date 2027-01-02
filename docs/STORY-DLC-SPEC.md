# Story DLC v1

The same external story graph drives the web player and the native gateway.
Native rendering additionally requires a matching local resource provider.
The server reads the original runtime, routes and asset index and constructs
a separate response projection. Private resources stay outside this repository.

## Native client 2.139.3

Build the original lighthouse demo from the workspace with an external
destination. Set PYTHONPATH to the directory containing your trusted local
story_resource_provider module. Use a new destination on each build.

```sh
cargo run --offline --release -p story-dlc -- examples/demo-native /private/dlc
python scripts/story_overlay.py /private/native /private/dlc/demo-native
```

Supply all active native pack directories to the second command. The optional
`--banner demo-native /private/alternate.png` replaces just this board. Use a
450 × 134, 8-bit RGBA PNG, with transparent corners and artwork inset from the
edge. The shared atlas stores separate color and alpha planes. The builder
appends aligned rows, preserves existing texture blocks, adds both sprite
aliases and reopens the resulting bundles before publishing the output.
The demo draws a lighthouse in Rust if the native banner field is omitted.
A pack may instead name a PNG under assets. Keep licensed artwork private.

```toml
[business]
story_mounts = ["dlc/demo-native"]
story_assets = "native"
```

Add these keys to an existing enabled runtime-pack configuration.
Use a fresh overlay directory for changes. Switch the configuration and
restart the server, then relaunch the client to refresh cached assets.
Removing the last mount or disabling all packs bypasses the overlay even
when story_assets remains set. Rebuild the atlas for the remaining set
when removing one of several native packs. Stale sets fail closed.
No file watcher or modification of the base database is required.

The external provider implements the following local calls used by
[scripts/story_overlay.py](../scripts/story_overlay.py).

* index() returns the encoded base index bytes. bundles() returns a map
  of resource names to base bytes for Banner/DownloadBanner,
  ScriptActionEncrypt/01 and ScriptActionEncrypt/ScriptFileList.
* open(name, bytes) returns a UnityPy environment. pack(name, env) returns
  client-ready bytes. members(env) maps text asset stems to object readers.
  encode(sid, utf8_bytes) and decode(sid, payload) handle AVG members.
  read_list(payload) and write_list(text) handle the newline-delimited
  file list. Keep all codec configuration in the local provider.
* pages(env) yields atlas reader, sprite tree and ordered color/mask
  texture readers. compress(image, 6, 90, 8) returns ASTC blocks.
  reader(bytes) wraps the stream as a UnityPy binary reader.

overlay.json pins the original index, all active native pack digest maps
and the three output bundles with SHA-256. The server checks those bindings,
replaces lengths and CRCs in a memory-only copy of the index, re-encodes
its checksum and serves the same verified bytes by alias and indexed hash.
Asset and master versions include the overlay identity. A missing provider
prevents building private bundles. The provider is never executed by the
server or selected by untrusted story data.

### AVG and native state

The native field sets script_base in 1900000..1999999. Reserve a consecutive
range covering the scenes and optional rewind entry. These aliases are
checked separately from the normal 18xxxxxxxx IDs. The phase-one start file
is the eight-digit zero-padded alias followed by 10.txt under avg. The
compiler emits scene, fade, actor, face, audio reference, message, choice
and end commands. Native references in each scene are independent of the
web filenames. For example, `"avg":{"background":10000,"transition":"black"}`.
Set sprites to up to three objects with integer id and face. Set bgm and
se to installed local resource identifiers. No recording is bundled.
Dialogue and labels are literals. Control delimiters are rejected.
Use one decision per scene. Native routeSelect numbers are one-based. Each option carries both its display number and its reported route ID, as in `？1,1：A`. Dialogue is paginated with explicit [r] breaks.
The server enforces flag guards even if a locked choice is visible.

Each war is a child of the gate list. The response combines mstWar, mstMap,
mstSpot, mstQuest, mstQuestPhase and unambiguous mstQuestRelease prerequisites.
A battle_encounter must contain source_quest for native play. Use an available
phase-one encounter compatible with the selected account. The demo uses
94061636. The gateway copies stage and background metadata and maps support
selection to the source quest. Signed /battle/setup builds a real battle
on disposable player tables and counters. Only the frozen encounter is
persisted in the DLC store. /battle/result validates the battle identity
and action record. Victory advances the graph. Defeat and retreat release
the encounter without advancing. No base reward settlement runs.

For a fixed story party, set `party_mode` to `locked_npc_only` and list one
to six `npcs` with unique slots 1 through 6. Give each guest a servant ID,
level, ascension, HP, ATK, three skill IDs and levels, and NP ID and level;
`equip` is optional. At least one guest occupies a front slot. Optional
`waves` replace source enemies with one to ten waves of one to three catalog
enemies each. The projection declares zero owned servants and the exact
party size, fixes the NPC followers, and marks the phase NPC only. The
gateway rejects owned servant IDs in every slot of `/eventDeck/setup` and
rejects owned party material in `/battle/setup` before constructing combat.

The native account key is the decimal local user ID. Bind a web control
token to that same ID only for authorized local control. Branch preflight
initializes the checkpoint. A valid /battle/scenario commits one transition.
Ending collection occurs on entry. Set rewind_id to a separate reserved
quest ID to expose a repeatable return to the first choice. Loading a slot
invalidates the pending encounter and restores only the run. Collected
endings survive. Login and result packets synthesize userQuest rows for
the client without writing them to the account. Ordinary login can still
apply the gateway's normal daily updates. Native battle resume after
interruption and mid-session pack switching are outside this protocol.

## Web player build and mount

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
into guarded choices or ordered `branches` on a `goto_scene`. Each branch
has `require_flags` and `goto_scene`; the first matching branch wins, and
the ordinary `goto_scene` is the fallback. Ensure at least one reachable
exit in each state.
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
ordinary transition and strike for a web-only battle. Each strike removes one HP.
Only the server can settle victory at zero HP and open the next quest.
There are no native party, currency or reward operations. Unknown credentials
return 401. Stale revisions, invalid actions and incompatible saves return
409. Refresh with view before retrying.

For native packs each scene reserves its script_id as a virtual clear
marker in the projected userQuest list. Only the current marker is clear.
Its mstQuestRelease condition hides sibling paths and follows rewinds.
The server checks the actual run again on entry. NPC menu wrappers use
the public quest ID while selection uses the source wrapper ID.

The sole writable store is runtime.root/story-dlc/progress.sqlite. A row
per (account, pack) holds the story digest, revision, run, slots and ending
collection. SQLite immediate transactions serialize changes. Every entry
into a choice scene saves auto-&lt;scene&gt; before effects. A run contains
the current scene, remaining encounter HP, flags and completed quest IDs.
Load restores the saved run and increments the revision. A story can declare
an optional top-level `persistent_flags` array of unique names (1 to 64 ASCII
letters, digits, underscores or hyphens). For each listed flag, the current
value overrides the checkpoint value on load, including native rewind.
Absent current values leave checkpoint values unchanged. Without the list,
all flags revert to the checkpoint. Slots and endings
survive. Named slots use 1 to 64 ASCII letters, digits, underscores or
hyphens and cannot start with auto-. An incompatible story digest blocks
reuse of that row. Keep the old pack for recovery or assign a new pack_id
for an incompatible revision. Removing the mount always leaves base play
available.

## Plaintext KAG3 adapter and external media

Run from the workspace. Use Python 3.10 or later, Pillow, FFmpeg with
an HCA decoder, and the trusted local provider described above.
External audio experiments require the .NET 10 SDK and VGAudio
2.2.1 from NuGet. Restore once before offline builds. The loopback
checker uses NumPy. External audio remains opt-in. The target client has
passed isolated playback of BYO `ciph=56` HCA with a locally supplied key;
keyless HCA and ADX have not passed that playback gate.
The IR importer uses only the Python standard library. The Cargo integration
test runs it via PYTHON, defaulting to py on Windows or python3 elsewhere.
All generated files belong in a private directory. For the procedural
sample, copy the two .ks files and both JSON files from
[examples/signal](../examples/signal) to /private/source first.

```sh
python examples/signal/generate.py /private/source/assets
python scripts/kag2ir.py /private/source /private/ir --entry start --pack signal
cargo run --offline --release -p story-dlc -- /private/ir /private/dlc
dotnet build scripts/hca -c Release
python scripts/story_overlay.py --experimental-audio /private/native /private/dlc/signal
python -B scripts/test_kag2ir.py
```

For a local HCA cipher-56 build, keep the key file outside this
repository. The builder rejects key files inside the repository. The file is
UTF-8 JSON with a 16-digit hexadecimal `key` and an
optional 4-digit hexadecimal `subkey` (both may have a `0x` prefix):

```json
{"key":"<16 hex digits>","subkey":"<4 hex digits>"}
```

Use `--hca-key-file /private/hca-key.json` with the `story_overlay.py` command
above. Alternatively set `LSG_BYO_HCA_KEY` and optionally
`LSG_BYO_HCA_SUBKEY` in the local environment; file and environment sources
cannot be combined. The builder passes the derived key to the VGAudio encoder
process through stdin, writes `ciph=56` with fresh header and frame CRC16,
and sets the AWB subkey. It never puts the key in a manifest or log. With no
key source, HCA remains `ciph=0`. For encrypted BGM cues, the builder retains
the known native template's final Sequence command and removes its two
attenuating commands. It validates the exact original command before editing
and leaves the HCA/AWB bytes untouched. In the isolated client comparison,
this raised the 440/880 Hz probe by 9.6 dB without clipping; the resulting
peak was about 4.5 dB below the sampled native title BGM peak at the same
device and host volume settings.

The keyless ADX v3 diagnostic fallback uses
`--audio-codec adx --acb-volume 0.02` with `--experimental-audio`. It retains
FFmpeg's ADX v3 header byte 18 and uses UTF pointers for the embedded AWB
header and hash. The ACB volume is an explicit experimental gain. ADX v3
still failed the target client listening test.

Only in a low-volume test environment, set story_mounts to ["dlc/signal"] and story_assets to "native".
Rebuild and restart as for a banner change. Supply a fresh output directory
for each stage. Keep the existing pack_id only for compatible upgrades.
The server checks the complete media set, collisions against the index
and route database, the original index digest, pack pins and file hashes.
New items use separate SYSTEM entries in the response index. Both the
logical alias and the provider's file name serve the same bytes. No new
row is inserted in a base database. Disabling every mount removes the
routes. Logs with LSG_ROUTE_RECEIPTS enabled include response lengths and
digests. They establish delivery only.

### Plaintext inputs

The importer reads .ks files recursively. Use globally unique labels
such as `*start|Station`. The title after the bar is informational.
Specify --title, --base, --script-base and --media-offset for side-by-side
packs. Choose disjoint ID ranges. Script references and media storage
paths use forward slashes relative to the source root. Keep file names
quoted when they contain spaces. No archive input or script execution
is supported. Untrusted macros cannot load Python.

* --encoding accepts auto, utf-8, utf-16le, shift-jis or gbk. Auto
  recognizes BOMs and common UTF-16LE patterns, then tries UTF-8 and
  requires an unambiguous legacy decoder. Supply an explicit encoding
  for ambiguous input. Use a consistent encoding per import.
* Use #Name or [speaker name=Relay] for a speaker. [r] inserts an
  explicit line break. [l], [p], [cm] and [er] end the current text
  page. The importer also accepts line commands starting with @.
  Use [s] to stop reading a block. Without an explicit exit, execution
  continues at the next label in the same file. A stopped or final block
  needs choices, a jump, or an exit supplied by a hook.
* [bg storage=assets/day.png] and [image layer=base storage=...] set
  the background. [ch storage=... pos=center] and non-base [image]
  display a complete expression. Reuse a position to switch faces.
  [hide pos=left] and [ch visible=false pos=left] remove the figure.
* [link target=*next]Continue[endlink] and [select text=Continue
  target=*next] create choices. Supply storage=routes.ks to check the
  target file. Use [jump target=*end] or its optional cond attribute.
  Keep a choice list at the end of a scene. Any reachable choice
  enables the native rewind quest. Before reaching a decision it restarts
  the prologue. Afterwards it restores the first decision reached on
  this run, including the completed quests and flags from the prologue.
* [eval exp="f.count=1"] supports =, += and -= on boolean or signed
  64-bit integer literals. f., tf. and sf. are distinct names in the
  same rewindable flag map. Persistent collection uses ending_id.
  [if exp="f.count>=1"], [elsif exp="!f.closed"], [else], [endif]
  accept nested conditions with one flag and an optional comparison
  against a literal. Missing flags read as zero. There is no general
  expression engine, dynamic storage, function call or inline scripting.
* Each distinct incoming flag state specializes a reachable label.
  Control-only jumps are folded into the edge. The server checks
  require_flags and commits the selected set_flags transactionally.
  The compiler stops at 512 control steps or 2048 specialized states.
  Split larger graphs or reduce unbounded counters. assets.json lists
  SHA-256 values for the flattened files under assets. story.json
  follows [the IR schema](story-ir.schema.json).

Place optional macro-map.json and hooks.json beside the source labels.
Keys in the macro map are lower-case command names without @. A string
selects an action. A rule can rename attributes and provide defaults.

```json
{
  "fg": {"op":"ch","args":{"src":"storage"},"defaults":{"pos":"center"}},
  "cg": "bg",
  "sel": "select",
  "noise": {"op":"se","defaults":{"cue":"98_switchtest"}}
}
```

Hooks use the label without the leading star. A battle normally uses
the block's jump or its next label as the victory destination. On a
choice block the importer inserts a combat quest before the original
dialogue and decision. An optional goto_scene beside battle_encounter
overrides the outgoing edges, including a stop at the end of a file.
An ending_id terminates the branch even if the source has a jump or
choices. No source edits are needed.

```json
{
  "channel":{"battle_encounter":{"name":"Channel","hp":3,"source_quest":94061636}},
  "home":{"ending_id":"true"}
}
```

### Timeline and texture provider

The optional scene timeline contains ordered events. at is a zero-based
dialogue index. Events run before that text, with the final index equal
to the number of dialogue entries available for a closing event.
Use the schema for images, speakers and audio commands. Files are flat
asset names. The legacy web fields retain their previous meanings.

* Back/back900000 through Back/back999999 use JPEG or PNG fitted to
  1920 × 1080 by centered cropping. Keep important content away from
  the sides. Alpha is discarded for a background.
* CharaFigure/1700000000 through CharaFigure/1799999999 require RGBA
  PNG with transparency. Fit the full pose into a 1024 × 1024 square.
  Use transparent padding to protect the silhouette at the sides.
  The renderer separates RGB and alpha and extends color under the
  edge before ASTC 6 × 6 compression. Both auxiliary face planes are
  blank. Each expression gets a separate figure ID. Native position
  codes are 0 left, 1 center and 2 right. Rebuild legacy AVG bundles
  that used the earlier incorrect position numbering.
* image_template(figure) returns a fresh local bundle environment
  and the texture stem. The background template has one texture and
  the figure has four with suffixes "", a, f, fa. The provider supplies
  image_pack(env), image_open(blob) and name_hash(logical_path).
  Only the new planes are written to the new resource stream. The
  builder reopens the bundle before publishing it.

### Stable native BGM and SE references

Use installed cue identifiers in a native scene timeline. The compiler
writes AVG commands only. No audio file, new resource route, audio
encoder or experimental switch is required. The identifiers below are
placeholders. Replace them with names present in the selected local
runtime. Identifiers are case sensitive and accept 1 to 64 ASCII
letters, digits, underscores or hyphens. The compiler checks syntax.
It cannot verify which cues a particular installation provides.

| Story IR op | KAG3 example | Compiled command |
| --- | --- | --- |
| native_bgm | `@native_bgm cue=Track_A` | `[bgm Track_A 0.1]` |
| native_se | `@native_se cue=Pulse` | `[se Pulse]` |
| stop_native_bgm | `@stop_native_bgm cue=Track_A` | `[bgmStop Track_A 0.1]` |
| stop_native_se | `@stop_native_se cue=Pulse` | `[seStop Pulse 0.1]` |

For example, use this timeline with two dialogue entries. Events sharing
an index run in list order. Stop the outgoing cue before starting its
replacement. A final stop at index 2 follows the last dialogue entry.

```json
[
  {"at":0,"op":"native_bgm","cue":"Track_A"},
  {"at":0,"op":"native_se","cue":"Pulse"},
  {"at":1,"op":"stop_native_se","cue":"Pulse"},
  {"at":1,"op":"stop_native_bgm","cue":"Track_A"},
  {"at":1,"op":"native_bgm","cue":"Track_B"},
  {"at":2,"op":"stop_native_bgm","cue":"Track_B"}
]
```

The [sample macro map](../examples/signal/macro-map.json) accepts
`@music id=Track_A`, `@effect id=Pulse`, `@effectoff id=Pulse` and
`@musicoff id=Track_A`. These four aliases rename id to cue.
Omit storage and file. For a native-only build replace all sample
external sound tags with resident cue tags and omit
`--experimental-audio` from the overlay command. Existing scene-entry
`avg.bgm` and `avg.se` references still work. The separate scene-level
`bgm` field names a web asset.

### Experimental external audio (disabled by default)

A known issue affects decoding. External audio is distorted in the CRI AtomEx playback
path. Investigation continues separately. The exact failing stage has
not been identified. The overlay builder requires explicit opt-in for
external sound events. Use only isolated diagnostics for this path.

The native client uses cue names and CRI packages. A raw WAV, OGG or
MP3 file under assets is input to the converter. It cannot be passed
as a filename to a native play command. Installed local cues remain
available through avg.bgm and avg.se. The timeline sound operation
uses an external file and a reserved cue. Music slots accept
`BGM_EVENT_9` followed by two to four digits, or `BGM_EVENT_` followed
by one uppercase letter and two uppercase letters or digits. Effects use
`9` followed by one uppercase letter or digit, any uppercase letter followed
by an uppercase letter or digit, or `9` followed by two to four digits, then
an underscore and ten ASCII identifier characters. Each SE prefix owns one
sheet. The fixed-width letter ranges fit the local single-cue template;
longer numeric names require a provider template with matching name width.
The builder rejects a path or name hash
already present in the native asset index.

The builder converts the input to stereo 44100 Hz HCA. A sound timeline event
may specify `input_gain` in `(0, 1]` and paired `loop_start` / `loop_end`
sample positions in the converted 44100 Hz stream. A gain below 1 is checked
for full-scale PCM samples before encoding. Loop points are written to the
HCA `loop` chunk; the encoder may omit audio after `loop_end`. The builder
checks the recovered loop points and frame CRC16. Client loop playback still
requires an isolated device test. The overlay command accepts
`--bgm-gain-db` from -96 through 0. Its default is 0. It multiplies each
external BGM's `input_gain` by the corresponding decibel ratio before HCA
encoding; SE gain is unchanged.

The builder fills a private CPK with ACB metadata and one AWB
stream. The local provider audio_layout() returns a bytearray with
zeroed waveform space, the old 13-byte name, AWB start, AWB size and
a map of absolute offsets. header and hash point to the embedded
28-byte AFS2 header and 16-byte AWB checksum. Single-row UTF tables supply column names, storage types and
locations for AcbVolume, WaveformTable and CueTable. name points to
the cue name. The local template must match these fields and include
the two same-stem .acb and .awb names. Shorter sheets are padded.
Long streams expand the blank AWB slot up to 64 MiB. Only the supported
two-entry CPK/TOC/ETOC layout is accepted; offsets, totals, embedded AWB
header and checksum are updated and checked. No encrypted input is accepted
by this adapter. A private provider is required for packaging.

For dialogue voice, add `{"at":0,"op":"voice","bank":900123,
"cue":"0_B000","file":"sample.wav"}` to a scene timeline. `0_B`
selects `Audio/Servants_<bank>.cpk.bytes` and `0_V` selects
`Audio/ValVoice_<bank>.cpk.bytes`. The `file` is optional when compiling
scripts against an already mounted voice bank; the overlay builder needs
it for each cue it packages. It accepts an optional `input_gain` in
`(0, 1]`. Multiple mono cues in one bank are ordered by their timeline
appearance. The packer requires a private `voice_layout(count)` provider
returning a matching multi-row ACB/CPK template, then replaces every
stream, validates the cue and waveform IDs, and emits encrypted HCA.
The compiler adds `[voiceStop <bank>_<cue>]` at each following dialogue page, including
wrapped pages and the end of a scene. A new voice event first stops the
previous cue. Voice packaging is opt-in via `--experimental-audio`.

For independent per-scene banks, run `python scripts/story_voice_banks.py
<input-ir> <fresh-output-ir> --first-bank 900100` before compiling. It copies
assets unchanged and assigns each scene and voice family a fresh bank with
dense `0_B000` or `0_V000` cue names. The original IR is left intact. A
provider whose local ACB template has more rows than a scene uses can pass
`--voice-template-count <rows>` to `story_overlay.py`; the packer fills unused
rows with generated silence and validates the full
Cue → Sequence → Track → Synth → Waveform mapping. Only the dense cues
present in the compiled script are played. Keep generated bank IDs clear of
other DLC and native routes; the overlay builder checks route collisions.

The same compiled DLC can contain over 1000 short scenes; IDs and source
quest bindings remain per scene. Runtime battle and NPC rows are projected
in memory from the immutable source pack. A locked NPC battle with no
selected Mystic Code equipment returns an empty equipment snapshot at
result time.

The compiler emits `[bgm BGM_EVENT_998 0.1]` and
`[cueSe SE_98 98_switchtest]` for the demo. Only the latter command
addresses the separate effect sheet. Use `@stopbgm cue=BGM_EVENT_998`
to emit a timeline event with op `stop_bgm` and the same cue.
The resulting `[bgmStop BGM_EVENT_998 0.1]` stops that track with
a 0.1 s fade. The client can repeat a background track even when
the file has no loop points. Specify the stop at the desired page.

The supported two-entry layout has a 6464-byte ACB at 4096 and the
streaming AWB at 12288. The packer checks the existing TOC sizes,
trims the AWB to the AFS2 end offset, adjusts the archive totals and
relocates the end table to a 2048-byte boundary. The stream starts
at AWB offset 32. The encoder writes unencrypted HCA 2.0 with a
96-byte header, 128 samples of delay and no loop. Frame count times
1024 less delay and padding must match the resampled input. Retain
EncodeType 2, two channels and AcbVolume 1.0. Set LoopFlag to 1,
ExtensionData to 65535, NumSamples to the exact PCM frame count and
CueTable.Length to the corresponding duration in the native time base.
The packer rejects unsupported layouts. It never attenuates the track.

**Playback status.** The supported template passed independent decoding
but the test client produced severe channel loss and noise. A control
with standard ADX v3 produced flat-topped output. Never deploy these
experimental packs to players. An offline pass alone cannot establish
client compatibility. Use low monitoring volume on an isolated device.

Run `python -B -m unittest discover -s scripts`. The tests check
direct and extracted byte equality, HCA metadata, duration, spectral
peaks, zero clipped samples and at least 35 dB overall signal-to-noise
ratio. `story_probe.probe(TONES)` and `probe(MULTI)` produce 4 s of
interleaved PCM16LE at 44100 Hz and -12 dBFS. Substitute these bytes
in the two diagnostic WAVs before compiling the isolated sample.
The first uses 440 Hz left and 880 Hz right. The second uses four
distinct test frequencies per channel. Record each separately.

Run `python scripts/check_loopback.py capture.wav --expected-peak DB --stop S`
with a signed PCM32 stereo 48000 Hz process recording, adding `--multi`
for the second probe. Supply an independently calibrated peak in dBFS
at the same monitor gain and the stop time in seconds from capture
start. Include at least 0.5 s of silence at the end. Inspect 80 windows
of 0.05 s for channel rejection of at least 35 dB, residual SNR of at
least 25 dB, dropouts and transients. The tone balance limit is 0.5 dB.
The checker also rejects excessive plateaus even after monitoring gain.

## Kaleidoscope Gate

When both original menus are present, the gateway groups them without
a reader. The terminal reuses the replay sprite if no art is available.
For a standalone atlas, run `python scripts/story_overlay.py gate-art --gate-only`
and put the resulting directory next to the configured asset index.
Automatic detection requires historical events and no explicit story assets.
When editing original artwork, maintainers regenerate the two stacked ASTC
6x6 planes and layout with `python scripts/gate_texture.py` (Pillow and
astc-encoder-py). Pack builders use the prepared planes directly with a
2048-wide source atlas. In this mode
the provider only needs index(), bundles() with Banner/DownloadBanner,
open(), pages(), reader() and pack(). The gateway accepts only
the atlas replacement with a matching base index and no additional media.
Use the full builder instead for chapters or native packs.

Generate the private reader overlay on the build host. Use the same runtime
master, language, script inventory, and base index as the gateway. Install
Pillow and msgpack alongside the operator's existing resource provider.

```sh
python scripts/story_overlay.py private/reader --gate-master runtime_master.sqlite
python scripts/story_overlay.py private/reader-plus private/dlc/demo-native --gate-master runtime_master.sqlite
```

The builder loads 30 original RGBA banners from assets/gate and verifies
their SHA-256 values. It replaces the two sprite names for each owned ID
on all pages and preserves other chapter sprites. Always build from the base
index. Rebuild the overlay when upgrading or changing the DLC list.

Main Story opens directly on the chapter banners used by Main Replay.
Chapter and section IDs stay stable. Event Stories keeps its year folders.
The builder no longer creates the six part banners. Existing overlays still
work because the gateway skips that menu level.

Optional --gate-labels titles.json accepts a UTF-8 array of 24 menu names
(gate, replay, archive, main reader, event reader, DLC, six reserved legacy
part names, then years 2015 through 2026). Keep all six reserved entries
so the year labels retain their positions. The builder still accepts
--gate-font for compatibility and ignores its value.
Labels do not redraw the 30 originals.

The provider adds two build-time methods. `script_names()` lists the local
numeric AVG filenames including their .txt suffix. `read_scripts(ids)`
yields (numeric string without suffix, decoded bytes) pairs for every
requested ID. Inventory and payload must agree. Use the local provider's
authorized language resources. Keep all source text, credentials, fonts,
compiled overlays and runtime databases outside the public repository.

Set `business.story_assets` to the generated directory. Leave
`business.story_mounts` empty for a reader-only build. When changing mounts,
rebuild from the same base with exactly the enabled native packs. Restart
the gateway and refresh the client index. The overlay manifest pins the
base index, files, localized labels, chapters and pack set. A chapter is
listed only if it contains readable script sections.

The reader reserves wars and maps 17500000 through 17509999, spots
1740000000 through 1740009999, quests 1750000000 through 1750999999,
and script bases 1800000 through 1899999. Reader IDs have no persisted
meaning. Every section starts at phase one. The gateway only accepts
authenticated scenario requests and returns no progression or reward
updates. The existing replay and historical entries retain their IDs.

For events 80064 and 80065 the reader also consumes the local
`mstEventScript` result table. The four rounds reference the same ordered
six team scripts per event. The compiler checks this layout before
specializing the original rank and random voice branches. Each team gets
three first-place readings and one other-place presentation. This does
not simulate rankings, write event flags, or synthesize missing dialogue.

Existing `[quest, script]` pairs remain valid. A result entry is an object
with `team` (1–6), `variant` (0 for other places, 1–3 for first place),
`script` (reserved script base) and `title` (local display name).
Result IDs follow all ordinary readings. Rebuild the private overlay and
use the updated gateway together when enabling these entries.
