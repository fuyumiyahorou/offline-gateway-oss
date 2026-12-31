# Nameless Corridor

The optional corridor uses the existing native story resource pipeline. The mounted
pack appears directly in Kaleidoscope Gate. No browser or client patch is needed.
Build the pack against the same local 2.139.3 master used by the gateway. Use
Python with msgpack, Pillow and your local story resource provider as described
in [the pack specification](STORY-DLC-SPEC.md). Keep generated output private.

```sh
cargo build --release -p story-dlc -p lsg-server
python scripts/corridor.py "$MASTER" target/release/story-dlc "$PACKS"
python scripts/story_overlay.py "$OVERLAY" "$PACKS/nameless-corridor"
```

On Windows, specify story-dlc.exe. Use a new output directory. Include all other
mounted packs in the overlay command and retain any reader options such as
`--gate-master`. Append the generated directory to `business.story_mounts`
and point `business.story_assets` at the matching overlay. Deploy the same
pack and overlay through the existing Android staging process. Preserve the
pack digest and the runtime story-dlc database when resuming a run. Back up
account and story state together while the gateway is stopped.

Select the floor heading to inspect relics and lineup, swap first and last,
or confirm abandonment. The other entry is the current encounter or choice.
Skipping a choice keeps it open. The equipment card belongs to the first
position. A loan replaces the second position for one fight including retries.
Losing or retiring spends a retry. A third loss ends the run.

Eight fights, two route choices and two camps lead to the final result.
Bosses on floors six and twelve use a second health bar. The five passive
effects are individually carried. A new run resets all combat benefits.
The UTC Monday week of entry determines the reward window. Reaching floors
3, 6, 9 and 12 earns cumulative caps of 10000, 30000, 60000 and 100000 QP.
Only the difference is delivered to the present box, including after a loss
or voluntary exit. No ordinary quest or inventory grants are applied.

The generator and server graph form one versioned unit. The war ID 1855000000
and script base 1955100 are reserved for this pack. Never substitute a different
story at these coordinates. An incompatible saved content digest fails closed.
