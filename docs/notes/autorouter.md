# Autorouter
How it is measured, and the numbers: `autorouter-tests.md`.

## Goals
- The best autorouter there is, not only better than Altium's. Report the numbers honestly.
- Every weak point is part of the goal: clean tracks, pairs with equal lengths, wide supply tracks, no tracks over gaps in the ground, speed on 12-layer boards.
- No setup: one click, defaults taken from the board itself. No LLM.
- Test on complex multi-layer boards of well-known companies that are open source.

## Crates
- `ecad-congest`: fast estimate of how routable a placement is; placement calls it in its inner loop. Plain input, no board type.
- `ecad-autoroute`: `route(&board, &rules, &compute, &watch) -> Outcome { copper, open, wanted, notes, ground_vias }`, `strip`, `Copper::add_to`; `route_as_wished` takes the wishes of a person, `route` those that the project holds. Command: `ecad route BOARD`, see its help. `ecad-advice` depends on it through `ecad-arrange`, so it can use `ecad-intent`, `ecad-roles`, `ecad-signal`, but not `ecad-advice`.

## Design
- `task` (what must be joined, from board and rules), `exits` (ways out of pads that are very close to each other), `grid` (maps per class and per kind of via), `own` (a net's own counted cells, so that many nets are searched at once), `price` (what 4x4 squares cost, worked out once for all nets), `guide` (rough look on these squares from the end), `search`, `route` (all nets at once, crossings get dearer each round, then settle, `rescue`, `improve`), `plane` (zones as planes with KiCad's gaps and spokes), `joined` (which parts of a net are connected), `world` (exact distances).
- After the search: `tidy` (pulls tracks tight without cutting planes, `guard` takes away what breaks a rule), `polish` (no tiny pieces or odd angles, ends in the middle of pads), `widen` (supplies as wide as their current needs), `real` (fills the zones for real, finds what is still open, corrects the planes; then it tries again), `bridge` (short tracks for pads with too few spokes).
- Each class has a usual and a small via (from the project's `via_dimensions`, else the rules' minimum, not below 0.4/0.2 mm).
- `current`: how much current flows where, from `ecad-intent`; it sets the width of supplies (a width per net, up to 3 mm; a person can ask for 5) and how many vias stand next to each other.
- `layers`: which layers are planes, from what fills them. Tracks cost 4 times as much there, so fast ones do not cut the ground. A via costs as much as 3 mm of track.
- A class has a width for each layer (rules of KiCad with a layer, such as those that `ecad-stackup` and the memory groups write), and so do pairs. The grid's step is the one that wastes least over all layers.
- Rules that forbid tracks on a layer or vias (`disallow`) are looked up with a track far away (`Net.barred`, `Net.no_vias`). Areas with a name are asked one by one: where a rule forbids something inside of them only, or everywhere but there, it becomes a wall (`Class.kept_out`, `kept_in`).
- Memory: a map is 4 bytes for each point, layer and combination of class and widths. Maps of planes only have the layers of their planes, and the nodes of a search are zeroed by the system when they are first touched. vme-wren: 3.1 GB of maps, 5 to 8 GB in all.
- Large openings in the solder mask with one net or none under them keep the tracks of others out.
- Copper of a part that has no net but lies on its pad (printed antennas) belongs to that pad. KiCad reports the tracks there, as it does the pad itself, unless the part is marked as a net tie. That holds for tracks of the usual width, which have to get to the pad; wider ones stay away from it (`Thing.spares`).
- The result must not depend on the number of cores.

## What a person wants (`wishes`)
- Nothing is needed. `Wishes`: only some nets, parts or an area; nets first or left out; layers of a net or class; no vias; main direction of a layer; price of a via; vias in pads; from when on gaps hold through all layers; widths; no vias between ground areas. Names are those of nets or classes, with `*` and `?`; a pattern does not mean the class `Default`. Kept in the project as text variables (`VARIABLES`, `ROUTE_...`), so KiCad keeps them, too.
- They become a `Plan` with all names looked up, which each `Task` carries (`Task::planned`). `first` works in stages: those nets are routed alone, their copper is added, the rest goes around it.
- Wished layers are 8 times cheaper than others and not forbidden, or pads on other layers could not be left. A rule is what forbids.
- `Outcome.notes` says which names do not exist, `Open.why` why something is open. The command routes a second time without the wishes that shape tracks and says what they cost (`Sum::costs`).
- In the window: "What I want", see [app-window](app-window.md). `wishes::means` tells whether a name means a net, for all who show wishes.
- These worked before: locked tracks stay, others stay unless asked, keepout areas, stopping with what is good so far and going on by hand or again.

- `strip` gives what the old tracks tell (`Before`), and routing again takes it as a weak wish: tracks that were wider than usual become so again (`Wide::Before`; what a person asks for is `Wide::Asked`), and vias that joined areas of a net come back to their places where there is room. The search only knows a few widths (`find_widths`, each one is a map); `widen` makes tracks exactly as wide as wished.

## Ground vias (`stitch`)
- After routing, with the zones filled for real, in this order: those that were there before; a grid in large pads of chips that have copper of their net on another layer (heat, `cool`); one for each surface-mounted pad (`serve`); one within 1.5 mm of each via of a fast signal; some all over. They are a twentieth of the wavelength of the fastest edge apart, but at least 5 and at most 10 mm.
- `serve`: each pad of a net with an area on another layer gets a via at most 3 mm from its edge, unless one is within 1.5 mm. It gets a short track to it if no area on its own layer joins the two. Before that, planes were of little use: pads of finished boards are up to 17.6 mm from the next way down, and ours were, too. Example `clear` tells the distances.
- They are laid last and only into free places, so they never take a connection: if the filled board has more open ones with them, those near the new gaps go again, for up to 5 rounds.
- `ROUTE_GROUND_VIAS` = `no` switches them off. Boards that are complete, trials of the placement (`trial`) and routing of only a part get none. `ground_vias` adds them to a finished board; `ecad make` and `ecad arrange --route` call it at the end.
- Trap: a plane that no pad goes through (inner planes, with surface-mounted parts only) was no target of the search, since it only looked for pieces with pads. So nets ran along the outside and 4 or 6 layers were no better than 2. The largest piece of a plane counts now even if it has no pads (`connect` in `route`).

## Crystals (`quiet`)
- The smallest area around a crystal and its capacitors costs others 11 times as much on all layers, so tracks only go through if there is no other way. The search has one price for all nets, so the straight ways that the crystal itself needs stay cheap; `tidy` counts the price for each net. Example `clear` tells what is left.
- With 5 times as much, one track of a full two-layer board still went through. 11 times needs more rounds on boards that are full around the crystal.

## Vias in pads
- Off unless wished. Only in surface-mounted pads that are narrower than 2.5 vias, and only with the whole hole inside (`Pin::misses`). In the search such a via costs 2.5 times as much, so it only comes where it saves room. Points of the grid near the middle of a pad are moved there for vias (`middles_of_pads`), or holes would not fit into pads that are hardly wider.
- `NewVia.in_pad` names the pad. The file says `capping` and `filling` for them (from file version 20250228 on), which the factory files know.
- They also lead off a layer that is forbidden for the net.

## Wide gaps (mains, isolation)
- Gaps come from clearance, creepage and physical clearance, whichever is largest.
- A slot does not help clearance (`Gap.air`), but it makes the way along the surface longer. `cuts` knows the corners of slots, holes and notches and the ways between them; `Thing::is_behind_slot` and `World::are_behind_slot` ask it when something is closer than its gap. It uses the surface of the design check for creepage (`ecad_shape::surface`), and is never less strict: slots less wide than 1 mm count as closed, as in IEC 60664-1 for usual dirt, unless the project says something else (`min_groove_width`).
- KiCad lets creepage be not even a nanometre short, unlike clearance, so it gets `SLACK` on top.
- No gap is ever made smaller: what cannot be laid with it stays open with `Why::Apart(gap)`. To know that the gap is the reason, the open nets are tried alone without the wide gaps (`find_reasons`).
- KiCad's clearance only holds on the same layer, so a mains track could lie 0.2 mm above one that people touch. From 4 mm on (`wishes::THROUGH`, with the reason there) gaps hold through all layers: things get a copy on the other layers (`Gap::NONE` for the classes that are near anyway), and `Task::is_apart` does the same for tracks. Fills do not know that; they need areas without copper.
- Nets with such gaps often have no way on a layout, and a search then looks at the whole board. `route_soon` stops after 60 ways in vain there (it helps after up to 285, so full time is still worth it for the best layouts, `take_time` in `trial.rs`). `near_slots` in `grid.rs` remembers what lines near slots are in the way of. A relay board took over 4 minutes without both and takes under 1 now.
- `tests/mains.rs` measures the least gap over all layers. KiCad 11 was asked about the same boards. Mains: nothing with 6.5 mm, 13 violations when the rule is changed to 12 mm. Slot: nothing, 4 violations when the slot is taken out. So it does look.

## Every connection
- `make_room` (for `rescue` and for pairs without a way): one net after the other takes the way it wants at a price for each net it crosses, and those lose the wires in its way and look for another one. Places that were fought for get dearer. Nothing ever crosses in between, so it does not go around in circles like rounds do when only a few nets are left that want the same place. It tries four prices, since no single one is best.
- Trap: the net that was just routed can be in conflict itself (with the lines from a pair to its pads, which cannot move), so its own wires are checked, too. The lines of pairs are blocked in the maps, or nets try to push them aside again and again.
- `Effort` limits the time: it counts the points looked at (never seconds, the result must be the same on every computer) and gives up after 10 times what the first ways took without any help, or 40 times in all.
- What stays open after that: another price for vias (`VIA_PRICES`, which leads to another order), slow pairs near the place lie apart, and in the last try fast ones, too.
- Fine chips: at 0.4 mm from pad to pad with tracks and distances of 0.2 mm, each track has to leave its pad on the line through its middle, exactly. `exits` finds such pads; points of the grid in front of them are moved onto these lines (`lanes`), and the first two steps belong to the pad alone (`Task.kept`), or a neighbour turns aside too soon. They are not kept where something is close in front of the pads, since then tracks have to turn at once.
- Points of the grid are shifted for the usual width first and then for the thinnest one, or gaps where only that fits are not found.

## Speed of the search
- In each round a net only moves if it still is in conflict when it is its turn (`is_needed`), and nets that took long the last time go first and together, so that no core waits.
- `Maps.changed` notes the squares where something changed; `Prices::update` looks at them again before the next batch. Until then `rough` is out of date.
- `guide` stops at the first start and goes on (`extend`) only when `search` gets to what it does not know yet. Between the middles of squares it interpolates, which saves a third of the points.
- Vias are put into the queue as one entry with the least they may cost, and only looked at when that comes up.
- Most of the time goes into rounds, and after that into `rescue`. How long a full board takes depends much on luck: the same change makes one board twice as fast and another twice as slow, so only compare sums over many boards.
- Conflicts cost at most `DEAREST` until few wires are left in conflict (`FEW`). Without that limit nets search half the board in late rounds; with it to the end, the last few never give in.
- Tried and not worth it: weighting the guess (1 to 2 % longer tracks, hardly faster), telling the processor what to load next, counting straight lines through squares, conflicts that get dearer faster (more vias).

## Pairs (USB, Ethernet, HDMI, CAN, sense lines)
- `pairs`: pads of P and N that lie next to each other are a *station*; places in front of it where both lines can start side by side are its *gates*, with a short *fan* from each pad. The links between stations are nets of their own (`Net.of_pair`), as wide as both lines.
- `lib::with_pairs`: all nets are planned at once with these fat ones; `split` draws two lines for each and evens out their lengths; then everything else is routed around them, starting from the planned ways. If connections stay open that way, the slow pairs next to them are given up, and in the last try also fast ones.
- The lines of pairs do not move once they are drawn, so all other nets must have a way before that. `draw` pulls pairs tight only where that cuts no plane, `make_room` moves single nets for a pair without a way, and `set_lines` tells the maps where both lines really are.
- If a connection stays open, `route_task` starts again with another price for vias (`VIA_PRICES`). Only in the last try are fast pairs near open connections given up.
- Trap: one net stands for its class when distances are asked for (`samples`). Next to its own partner it would get the smaller gap of the pair, so there the other line stands for the class (`gaps_to`).
- Sides: which line is left is fixed at both ends. The search has 4 copies of all layers for pairs (side at the start, had a via or not); lines change sides at a via.
- Pairs with an impedance or of a fast bus get equal lengths. Slow ones (CAN, sense lines) only lie together, and not if that means a long way around.
- Trap: the second pass only keeps the planned ways if its grid is the same. So step, shifts of the points and the widths of the classes must not depend on the pairs.
- The two lines of a crystal are not a pair, whatever their names: side by side they only load each other.
- Known gaps: a pin in front of the pads that both lines have to go around on different sides (issue6039); three stations where one has room for one link only (issue14559: the short rest runs apart, 9 mm difference); vias at tight gates (issue11814).

## State and next steps (2026-12-26)
Merged: pull requests 114 and 141, wide supplies and pairs, then planes free of tracks and the faster search, then every connection. Then a width for each layer, wishes, vias in pads and wide gaps, then ground vias, a way down for each ground pad, widths of old tracks and room for crystals. Next, in this order, after the known gaps of pairs:
1. The fast tracks that still cross gaps (numbers in `autorouter-tests.md`; `TELL=plane-gap` of `quality` shows them). Fewer rounds on full boards. Widths for the wanted impedance; pairs no wider than the rules of each layer allow (vme-wren `zdiff_100R_inner`: 0.1 mm).
2. vme-wren (12 layers, 1036 nets), before the faster search: first plan complete after 98 s, then 130 to 270 s per round, 10 GB of memory, 42 s to set up. After that thor, VCU118, issue25955, issue23053. Weigh it together with the GPU.
3. GPU on wgpu, choice of devices. 4. Blind vias. 5. Lengths of groups: run `ecad-tune` after routing, before pouring. 6. Numbers on all boards, also against Freerouting.

## Devices
- Preferences like Blender's: CPU only with a chosen limit on cores, GPU only, or both together. Default is automatic, and the CPU alone must give the same quality.
- The GPU code can be written without a card. It then needs a test on a real one: one small ready-built program that compares CPU and GPU on the same boards, speed and quality.
