# M60.4's demonstrated criterion: a screen for the column fed hot from its
# furnace (docs/DESIGN.md §65).
#
# The heat-balance cascade (M60.1), the reflux that rises past the column's
# limit (M60.2), and the pumparounds of a realistic crude unit (M60.3) ran only
# in tests and the CLI. This scene draws them, on any of three shipped plants:
#
#   crude       scenarios/crude_unit.toml — a crude unit: a furnace firing a
#               270 °C crude to 355 °C, a ten-stage column with naphtha,
#               kerosene, diesel and gas oil drawn above the feed and three
#               pumparounds. Its keys stop at the range measured safe (§65.9),
#               widened when M61 gave the column a Newton solve (§66.7).
#   hot         scenarios/crude_column_hot_feed.toml — a light crude fed 100 K
#               past its bubble point; fire the furnace through the column's
#               limit and watch the reflux rise past its setting.
#   overheated  scenarios/crude_column_overheated.toml — that column already
#               past its limit, running above the reflux it is set to.
#   stripped    scenarios/crude_unit_stripped.toml — the crude unit with no
#               reboiler (M64, §69): its bottom stripped by steam alone, the
#               furnace carrying the heat, the reflux a result. Its keys are
#               the furnace, the steam valve and the pumparounds (the user's
#               decision 2, §69); the reflux keys say why they do nothing.
#   cold        scenarios/crude_unit_cold.toml — that crude unit before its
#               start-up (M66, §71): the furnace low, the column on its
#               reboiler. Start it: fire the furnace, take the pumparounds off,
#               walk the reboiler down from the duty it runs at (T/G), free it
#               again (Y). Where the feed is still too cool for a step the
#               column cuts its gas oil back (M67, §72) and the product reads
#               in warning with how far it is cut; a step even that cannot
#               carry is declined, the column keeping the duty it ran at.
#   loops       scenarios/crude_unit_loops.toml — the crude unit on thirteen
#               trays, its three pumparounds loops on the map (M72, §77): each
#               a pump and a cooler, back into the tray above. Its keys move
#               the three loops together: their flow as a share of the file's
#               (E/D) and their return temperatures from the file's (R/F); the
#               heat each takes out is the result. A loop whose cooler runs at
#               its limit returns warmer than set and reads in warning.
#   trays       scenarios/crude_unit_trays.toml — that loop plant with its
#               trays sized (M73, §78): six sections of four-pass sieve trays,
#               each stage at its own pressure. The loop plant's keys; each
#               tray reads its share of flood, and one that floods (too much
#               vapour) or weeps (too little) is marked on the column. The
#               keys go past both: the column runs on, its trays named.
#   holdup      scenarios/crude_unit_holdup.toml — that tray plant holding
#               liquid (M74, §79): on its trays, in a reflux drum and in its
#               base, so a key moved takes minutes to reach the products. Its
#               reboiler starts held: the distillate holds the drum's level,
#               the bottoms the base's, the reflux as set. T/G hold the
#               reboiler higher or lower, Y frees it to hold the base's level
#               itself. A drum or base run dry or full is shown, not refused.
#   overfill    scenarios/crude_unit_overfill.toml — that holding plant with
#               a condenser that can run out, an operator's drain on its drum
#               and a relief valve on its top piped to a flare (M75, §80). C
#               cuts the condenser's cooling water (the case the valve is
#               sized for) and restores it; X puts the column on total reflux
#               and takes it off; V shuts the drum's drain to slop or opens
#               it. Past its condenser the column's pressure rises; at 3.52
#               bar the relief lifts and vents to the flare; at 4.05 bar it is
#               held with an alarm.
#   pumps_grade scenarios/crude_unit_holdup_pumps_grade.toml — the holding
#               plant with a pump on each product line, its tanks at grade
#               (M86.5, §84.5). F1–F5 stop and start the naphtha, kerosene,
#               diesel, gas oil and residue pumps. A stopped pump's product
#               falls to about half (the column still pushes some through it);
#               what its line cannot take stays in the column: the drum or the
#               base fills, or a side product's rest leaves with the naphtha
#               and the residue. Its other keys work too, inside the holding
#               plant's box (the user's decision, §84.7), but that box was
#               measured without product lines: the screen says each result
#               is untested here, and a setting may stop the plant.
#   pumps_lifted scenarios/crude_unit_holdup_pumps_lifted.toml — the same with
#               its tanks on high ground: a stopped pump stops its product, and
#               the drum or the base fills to slop.
#   pressure    scenarios/crude_unit_pressure.toml — the overfill plant with
#               its pressure from physics (M89, §86): a loop on the column's
#               top pressure floods or frees its condenser's tubes, the
#               condenser on its cooling water, the feed on a flow loop and the
#               furnace on an outlet temperature loop. O/L the water warmer or
#               colder, U/J more or less of it; A/Z the feed up or down; M the
#               pressure loop to MANUAL (its tubes held) and back; H the
#               furnace's loop to MANUAL (its firing held) and back. Up/Down
#               move the furnace loop's setpoint, or in MANUAL its firing.
#   overhead    scenarios/crude_unit_overhead.toml — the pressure plant
#               measured where a real crude unit measures it, on its reflux
#               drum (M90, §87): the loop holds the drum at 1.23 bar and the
#               column's top runs 0.57 bar above it, the friction its vapour
#               meets in the overhead line and the condenser; less vapour and
#               the gap closes. The pressure plant's keys.
#
#   joined      scenarios/crude_unit_hydrocracker_nitrogen_main.toml — the drum plant
#               feeding a hydrocracker (M91.6, §88.6): its gas oil goes to the
#               reactor's feed drum, its reactor to the same flare. The drum
#               plant's keys, and beside the gas oil what the reactor does with
#               it; the reactor screen draws that up close on the same running
#               plant (Enter, the map, Enter pointing at the unit). The keys'
#               range is the drum plant's, measured again here (M91.7, §88.7).
#               Nitrogen holds its overhead out of a vacuum (M94, §92): M, then
#               L to 5 °C water. Its vent takes the drum's own vapour, any
#               nitrogen with it, to the flare (M95.1, §94): N puts light gas
#               into the crude, B takes it out again. The vent is on a pressure
#               loop of its own (M96, §95), which holds the drum at 1.25 bar
#               when the condenser cannot; . and , move that target. The
#               nitrogen's main feeds the reactor's drum too (M99, §99): B on
#               the reactor screen loses it for both.
#
# Same rule as every screen: this script computes nothing physical. Every
# number it draws is a snapshot field — the stage temperatures and vapour, the
# feed's flash, the reflux the column RAN at, the duties — and every refusal it
# shows is the engine's own message. The one rule it adds is the screen's own:
# its keys stop at each plant's safe range (the user's decision, §65.9), and it
# says so when a key would go past it. Display units only: kelvin to °C, watts
# to MW (CLAUDE.md rule 4).
#
# Interactive:  godot --path . res://demo/column.tscn
#               (keys listed on screen and in _input; 1 / 2 / 3 / 4 / 5 / 6 / 7 / 8 / 9 / 0 / - / = / \ / K switch plants,
#               Esc goes to the menu, F11 full screen)
#               Enter: the plant map, on this same running plant (M84; the
#               map's Enter opens this screen on a plant it draws, as it stands)
# Recorded:     godot --headless --path . res://demo/column.tscn --quit-after 20000 -- --auto [--plant=hot]
#               ...runs that plant's scripted timeline (TIMELINES) and prints a
#               `t=` line at a fixed interval plus one line per command.
# Screenshots:  add --shots=<dir> to a WINDOWED --auto run to save a PNG at each
#               scripted event.
extends Node2D

const Screen := preload("res://demo/screen.gd")

## The plants, the names on each the scene draws, and the range its keys stay
## inside. A name missing from a plant is a load-time halt, not a guess.
## `draws` lists each product's pipe and label TOP-DOWN, the order the
## column's own `draws` list them.
const PLANTS := {
	"crude":
	{
		"scenario": "res://scenarios/crude_unit.toml",
		"title": "A crude unit: furnace, column, three side draws and three pumparounds",
		"furnace": "furnace",
		"feed_pipe": "transfer_line",
		"draws":
		[
			["naphtha_draw", "naphtha"],
			["kerosene_draw", "kerosene"],
			["diesel_draw", "diesel"],
			["gas_oil_draw", "gas oil"],
			["residue_draw", "residue"],
		],
		"ticks_per_frame": 8,
		# The keys' region, measured on the screen's grid (M67.3, §72.8): a
		# setting is allowed where its one jump from the file's state and both
		# walks to it (reflux first, pumparounds first) ran. Since M67.1 a draw
		# whose tray runs short is cut back rather than the column halting, so
		# the region reaches below M61.2's box (§66.7); a low reflux with the
		# pumparounds low or off is still past the column's edge. The box below
		# is the grid's outer limits.
		"region": "res://demo/column_region_crude.json",
		"furnace_mw": [0.0, 40.0],
		"reflux": [0.5, 15.0],
		"pumparounds": [0.0, 4.0],
		"range_ref": "§72.8",
	},
	"hot":
	{
		"scenario": "res://scenarios/crude_column_hot_feed.toml",
		"title": "A light crude fed hot: fire the furnace through the column's limit",
		"furnace": "preheater",
		"feed_pipe": "hot_feed_line",
		"draws":
		[
			["naphtha_draw", "naphtha"],
			["distillate_draw", "distillate"],
			["bottoms_draw", "bottoms"],
		],
		"ticks_per_frame": 8,
		# The coil stays under its tube limit to about 110 MW (§65.8); past the
		# column's limit the reflux rises, so any setting runs.
		"furnace_mw": [0.0, 110.0],
		"reflux": [0.0, 8.0],
	},
	"overheated":
	{
		"scenario": "res://scenarios/crude_column_overheated.toml",
		"title": "The same column past its limit: it runs above the reflux it is set to",
		"furnace": "preheater",
		"feed_pipe": "hot_feed_line",
		"draws":
		[
			["naphtha_draw", "naphtha"],
			["distillate_draw", "distillate"],
			["bottoms_draw", "bottoms"],
		],
		"ticks_per_frame": 8,
		"furnace_mw": [0.0, 110.0],
		"reflux": [0.0, 8.0],
	},
	"stripped":
	{
		"scenario": "res://scenarios/crude_unit_stripped.toml",
		"title": "A crude unit stripped by steam: no reboiler, the reflux a result",
		"furnace": "furnace",
		"feed_pipe": "transfer_line",
		"steam_valve": "steam_valve",
		"steam_pipe": "stripping_steam",
		"draws":
		[
			["naphtha_suction", "naphtha"],
			["water_draw", "sour water"],
			["kerosene_suction", "kerosene"],
			["diesel_suction", "diesel"],
			["gas_oil_suction", "gas oil"],
			["residue_suction", "residue"],
		],
		# Measured on the screen (M64.4, §69.10): 5 ms a tick settled, 10–12
		# over its first 600 ticks and 24–26 while the coil drifts after a
		# furnace step (ledger A29); three ticks keep a settled frame near 15 ms.
		"ticks_per_frame": 3,
		# The keys' region, measured on the screen's grid (M67.4, §72.9): each
		# run starts from the file with its coil settled at the furnace's own
		# temperature, and a setting is allowed where the one jump of the
		# steam and the pumparounds and both walks to it ran. Since M67.1 the
		# gas oil is cut back where its tray runs short, so the furnace reaches
		# down to 37.5 MW (M64.4's box stopped at 52.5); under it the plant
		# cannot start held at zero (C18) and is not measured. The pumparounds'
		# ceiling rises with the furnace and the steam, 8–10 MW at 37.5 to the
		# grid's 12 from 55 MW. The top is the user's (§69.10): at 65 MW at
		# least about 76 % of the feed boils off by mass, near a real flash
		# zone's 60–75 %. The region also holds each furnace's settled coil:
		# a press is judged at the coil as it stands, too.
		"region": "res://demo/column_region_stripped.json",
		"furnace_mw": [37.5, 65.0],
		"steam": [0.05, 1.0],
		"pumparound_mw": [0.0, 12.0],
		"range_ref": "§72.9",
	},
	"cold":
	{
		"scenario": "res://scenarios/crude_unit_cold.toml",
		"title": "A crude unit before its start-up: hand the reboiler down as the feed heats",
		"furnace": "furnace",
		"feed_pipe": "transfer_line",
		"steam_valve": "steam_valve",
		"steam_pipe": "stripping_steam",
		"draws":
		[
			["naphtha_suction", "naphtha"],
			["water_draw", "sour water"],
			["kerosene_suction", "kerosene"],
			["diesel_suction", "diesel"],
			["gas_oil_suction", "gas oil"],
			["residue_suction", "residue"],
		],
		# Not measured on the screen yet: the machine was under other load when
		# this plant was added (M66.4, §71.11). The stripped plant's three.
		"ticks_per_frame": 3,
		# The reboiler on keys (T/G, Y): a hold the column cannot run at yet is
		# declined (M66.2). While it is held, measured on the start-up's walk
		# and after it lands (M67.5, §72.10): the furnace down runs to 37.5 MW,
		# the pumparounds to 50 %; the steam down does not (mid-walk), so it
		# stays. M66.4 held all three (§71.11). Free, the keys' region,
		# measured as the stripped plant's (§72.10).
		"reboiler": true,
		"held_limits": {"furnace_min": 37.5, "pumparounds_max": 0.5},
		"region": "res://demo/column_region_cold.json",
		"furnace_mw": [20.0, 65.0],
		"steam": [0.05, 1.0],
		"pumparounds": [0.0, 1.0],
		"range_ref": "§72.10",
	},
	"loops":
	{
		"scenario": "res://scenarios/crude_unit_loops.toml",
		"title": "A crude unit on thirteen trays: its pumparounds loops, a pump and a cooler each",
		"furnace": "furnace",
		"feed_pipe": "transfer_line",
		"draws":
		[
			["naphtha_draw", "naphtha"],
			["kerosene_draw", "kerosene"],
			["diesel_draw", "diesel"],
			["gas_oil_draw", "gas oil"],
			["residue_draw", "residue"],
		],
		# Measured on the screen (M72.6, §77.15): 1.0–1.1 ms a tick through its
		# timeline, so eight ticks keep a frame near 9 ms.
		"ticks_per_frame": 8,
		# The keys' region, measured on the screen's grid (M72.6, §77.15), the
		# crude unit's routes with four keys: the three loops move together,
		# their flow a share of the file's and their return temperatures moved
		# from the file's (the user's decision). The furnace steps 5 MW here,
		# so the grid fits the hour a measurement batch may take.
		"region": "res://demo/column_region_loops.json",
		"furnace_step_mw": 5.0,
		"furnace_mw": [0.0, 40.0],
		"reflux": [0.5, 15.0],
		"loop_flow": [0.0, 2.0],
		"loop_return_k": [-60.0, 60.0],
		"range_ref": "§77.15",
	},
	"trays":
	{
		"scenario": "res://scenarios/crude_unit_trays.toml",
		"title": "The loop plant on sized trays: each tray floods or weeps, each stage at its own pressure",
		"furnace": "furnace",
		"feed_pipe": "transfer_line",
		"draws":
		[
			["naphtha_draw", "naphtha"],
			["kerosene_draw", "kerosene"],
			["diesel_draw", "diesel"],
			["gas_oil_draw", "gas oil"],
			["residue_draw", "residue"],
		],
		# Measured on the screen (M73.4, §78.11): 1.1–1.6 ms a tick through its
		# timeline (each tick re-solves the trays' pressures), so six ticks
		# keep a frame near 9–10 ms.
		"ticks_per_frame": 6,
		# The keys' region, measured on the loop plant's grid and routes
		# (M73.4, §78.11), each run settled 1 000 ticks after its last move
		# (the user's choice: a tick here re-solves the trays' pressures,
		# about three times the loop plant's cost). The region holds only
		# where the column runs: a flooding or weeping tray is shown, not
		# refused (the user's decision 4, §78).
		"region": "res://demo/column_region_trays.json",
		"furnace_step_mw": 5.0,
		"furnace_mw": [0.0, 40.0],
		"reflux": [0.5, 15.0],
		"loop_flow": [0.0, 2.0],
		"loop_return_k": [-60.0, 60.0],
		"range_ref": "§78.11",
	},
	"holdup":
	{
		"scenario": "res://scenarios/crude_unit_holdup.toml",
		"title": "The tray plant holding liquid: a key moved takes minutes to reach the products",
		"furnace": "furnace",
		"feed_pipe": "transfer_line",
		"draws":
		[
			["naphtha_draw", "naphtha"],
			["kerosene_draw", "kerosene"],
			["diesel_draw", "diesel"],
			["gas_oil_draw", "gas oil"],
			["residue_draw", "residue"],
		],
		# Measured on the screen (M74.4, §79.8): 1.1–1.6 ms a tick through its
		# timeline, 3.0 ms while the reboiler held at 150 MW floods the column
		# — five ticks keep that frame under 16 ms.
		"ticks_per_frame": 5,
		# The reboiler on keys (T/G, Y): it starts held, the distillate and
		# the bottoms on the drum's and base's levels (scheme B, §79.1); freed,
		# the reboiler holds the base's level itself (A).
		"reboiler": true,
		"furnace_step_mw": 5.0,
		"furnace_mw": [0.0, 40.0],
		"reflux": [0.5, 15.0],
		"loop_flow": [0.0, 2.0],
		"loop_return_k": [-60.0, 60.0],
		# The keys' range, a box (M74.4, §79.8; the user's choice): every key
		# over the tray plant's box, the reboiler free or held 0–215 MW.
		# Measured: 300 single moves, 48 runs freed for two hours (with the
		# tray plant's refused settings), 200 walks of presses switching held
		# and free, 32 holds at 80 MW and 16 at 215 MW an hour at the box's
		# corners — every one ran. Below 80 MW a stage may stop boiling (M74.5,
		# §79.9–§79.10): the 70 held runs an hour at 0–70 MW at the box's
		# corners and 200 single moves at 0–80 MW, every one ran.
		"reboiler_mw": [0.0, 215.0],
		"range_ref": "§79.8, §79.13",
		# The drum's and base's levels over the last twenty minutes, drawn
		# where the furnace is on the other plants (M83, the user's choice):
		# here a key moved takes minutes to reach them.
		"level_chart": true,
	},
	"overfill":
	{
		"scenario": "res://scenarios/crude_unit_overfill.toml",
		"title": "The holding plant overfilled: its condenser can run out, its relief vents to the flare",
		"furnace": "furnace",
		"feed_pipe": "transfer_line",
		"draws":
		[
			["naphtha_draw", "naphtha"],
			["kerosene_draw", "kerosene"],
			["diesel_draw", "diesel"],
			["gas_oil_draw", "gas oil"],
			["residue_draw", "residue"],
		],
		# Measured on the screen (M75.4, §80.7): 1.2–1.3 ms a tick at rest,
		# 3–11 ms while the pressure moves, 28.7 ms the first 30 s after the
		# cooling is cut (the pressure solve's trials) — two ticks a frame keep
		# that worst frame near 60 ms, the rest under 25.
		"ticks_per_frame": 2,
		# The reboiler on keys (T/G, Y): it starts held, the distillate and
		# the bottoms on the drum's and base's levels (scheme B, §79.1); freed,
		# the reboiler holds the base's level itself (A).
		"reboiler": true,
		# Its condenser a limit, its drain and its relief (M75): C, X and V.
		"overhead": true,
		"furnace_step_mw": 5.0,
		"furnace_mw": [0.0, 40.0],
		"reflux": [0.5, 15.0],
		"loop_flow": [0.0, 2.0],
		"loop_return_k": [-60.0, 60.0],
		# The keys' range, the holding plant's box (M74.4, §79.8), measured
		# again with the pressure moving (M75.4, §80.7): its 48 corners each
		# with the cooling cut or total reflux, and 48 half-hour walks of a
		# random key a minute — cooling, total reflux and the drain among them —
		# every one ran once the pressure solve stepped back from a trial the
		# column's step could not settle.
		"reboiler_mw": [0.0, 215.0],
		"range_ref": "§79.8, §80.7",
	},
	"pumps_grade":
	{
		"scenario": "res://scenarios/crude_unit_holdup_pumps_grade.toml",
		"title": "The holding plant, its tanks at grade: a stopped product pump cuts its product to about half",
		"furnace": "furnace",
		"feed_pipe": "transfer_line",
		"draws":
		[
			["naphtha_suction", "naphtha"],
			["kerosene_suction", "kerosene"],
			["diesel_suction", "diesel"],
			["gas_oil_suction", "gas oil"],
			["residue_suction", "residue"],
		],
		# Each product's pump, top-down as `draws` (M86.5, §84.5): F1–F5.
		"product_pumps": ["naphtha_pump", "kerosene_pump", "diesel_pump", "gas_oil_pump", "residue_pump"],
		# The holding plant's frame budget (M74.4): its column, five lines more.
		"ticks_per_frame": 5,
		# Every key on, inside the holding plant's box (§79.8) — measured
		# without product lines, so untested here (the user's decision,
		# §84.7): the screen says so with every result, and a setting may
		# stop the plant.
		"untested": true,
		"reboiler": true,
		"furnace_step_mw": 5.0,
		"furnace_mw": [0.0, 40.0],
		"reflux": [0.5, 15.0],
		"loop_flow": [0.0, 2.0],
		"loop_return_k": [-60.0, 60.0],
		"reboiler_mw": [0.0, 215.0],
		"range_ref": "§79.8, untested with product lines: §84.7",
		"level_chart": true,
	},
	"pumps_lifted":
	{
		"scenario": "res://scenarios/crude_unit_holdup_pumps_lifted.toml",
		"title": "The holding plant, its tanks on high ground: a stopped product pump stops its product",
		"furnace": "furnace",
		"feed_pipe": "transfer_line",
		"draws":
		[
			["naphtha_suction", "naphtha"],
			["kerosene_suction", "kerosene"],
			["diesel_suction", "diesel"],
			["gas_oil_suction", "gas oil"],
			["residue_suction", "residue"],
		],
		# Each product's pump, top-down as `draws` (M86.5, §84.5): F1–F5.
		"product_pumps": ["naphtha_pump", "kerosene_pump", "diesel_pump", "gas_oil_pump", "residue_pump"],
		# The holding plant's frame budget (M74.4): its column, five lines more.
		"ticks_per_frame": 5,
		# Every key on, untested, as the plant at grade (§84.7).
		"untested": true,
		"reboiler": true,
		"furnace_step_mw": 5.0,
		"furnace_mw": [0.0, 40.0],
		"reflux": [0.5, 15.0],
		"loop_flow": [0.0, 2.0],
		"loop_return_k": [-60.0, 60.0],
		"reboiler_mw": [0.0, 215.0],
		"range_ref": "§79.8, untested with product lines: §84.7",
		"level_chart": true,
	},
	"pressure":
	{
		"scenario": "res://scenarios/crude_unit_pressure.toml",
		"title": "The overfill plant, its pressure from physics: a loop floods or frees its condenser's tubes",
		"furnace": "furnace",
		"feed_pipe": "transfer_line",
		"draws":
		[
			["naphtha_draw", "naphtha"],
			["kerosene_draw", "kerosene"],
			["diesel_draw", "diesel"],
			["gas_oil_draw", "gas oil"],
			["residue_draw", "residue"],
		],
		# Measured on the screen (M89.3, §86.3).
		"ticks_per_frame": 2,
		"reboiler": true,
		# Its condenser, drain and relief (M75): C, X and V.
		"overhead": true,
		# Its pressure loop and water (M89.1–M89.2), its charge and furnace
		# loops (M89.3), on keys: the loops by name, the charge's pipe.
		"pressure_loop": "column_pressure",
		"charge_loop": "charge_flow",
		"charge_pipe": "charge_line",
		"outlet_loop": "outlet_temperature",
		"furnace_step_mw": 5.0,
		"furnace_mw": [0.0, 40.0],
		# The furnace loop's setpoint [°C], the feed as a share of the file's,
		# the water's inlet [°C] and its flow as a share of the file's.
		"outlet_c": [330.0, 380.0],
		"feed_share": [0.5, 1.0],
		"water_c": [5.0, 65.0],
		"water_share": [0.0, 1.0],
		"reflux": [0.5, 15.0],
		"loop_flow": [0.0, 2.0],
		"loop_return_k": [-60.0, 60.0],
		"reboiler_mw": [0.0, 215.0],
		"range_ref": "§86.3",
	},
	"overhead":
	{
		"scenario": "res://scenarios/crude_unit_overhead.toml",
		"title": "The pressure plant measured at its reflux drum: the column's top runs above it by its overhead line's friction",
		"furnace": "furnace",
		"feed_pipe": "transfer_line",
		"draws":
		[
			["naphtha_draw", "naphtha"],
			["kerosene_draw", "kerosene"],
			["diesel_draw", "diesel"],
			["gas_oil_draw", "gas oil"],
			["residue_draw", "residue"],
		],
		# Measured on the screen (M90.2, §87.2).
		"ticks_per_frame": 2,
		"reboiler": true,
		# The pressure plant's overhead, loops and keys (M89.3), the drum's
		# pressure and the top's both on the panel (M90.2).
		"overhead": true,
		"pressure_loop": "column_pressure",
		"charge_loop": "charge_flow",
		"charge_pipe": "charge_line",
		"outlet_loop": "outlet_temperature",
		"furnace_step_mw": 5.0,
		"furnace_mw": [0.0, 40.0],
		"outlet_c": [330.0, 380.0],
		"feed_share": [0.5, 1.0],
		"water_c": [5.0, 65.0],
		"water_share": [0.0, 1.0],
		"reflux": [0.5, 15.0],
		"loop_flow": [0.0, 2.0],
		"loop_return_k": [-60.0, 60.0],
		"reboiler_mw": [0.0, 215.0],
		# The pressure plant's key range, measured on this plant (M90.3,
		# §87.4): every corner, vacuum restore and walk ran.
		"range_ref": "§87.4",
	},
	"joined":
	{
		"scenario": "res://scenarios/crude_unit_hydrocracker_nitrogen_main.toml",
		"title": "The drum plant feeding a hydrocracker: push the crude unit and see what reaches the reactor",
		"furnace": "furnace",
		"feed_pipe": "transfer_line",
		"draws":
		[
			["naphtha_draw", "naphtha"],
			["kerosene_draw", "kerosene"],
			["diesel_draw", "diesel"],
			["gas_oil_draw", "gas oil"],
			["residue_draw", "residue"],
		],
		# The reactor its gas oil feeds (M91.6), drawn up close on the reactor
		# screen, the same running plant: what of it this screen reads out, by
		# name — the drum the draw fills, the charge, the bed and its trip, and
		# the drum's way to the tank.
		"reactor":
		{
			"drum": "feed_drum",
			"charge": "charge_inlet",
			"bed": "gas_oil_bed",
			"trip": "bed_high",
			"divert": "divert_rundown",
		},
		# Its slate's two members no product bar carries, left off the legend: the
		# nitrogen has its own line on the panel.
		"absent": ["hydrogen", "nitrogen"],
		# The crude and its light gas [mass %] on N and B (M95.1, §94).
		"crude": "crude_source",
		"vent_pipe": "drum_vent_flare_line",
		"light_gas_pct": [0.0, 3.0],
		# The vent's own loop and its target [bar] on . and , (M96, §95).
		"vent_loop": "drum_vent_pressure",
		"vent_bar": [1.25, 1.6],
		# The drum plant's keys and box, measured again with the reactor on its
		# gas oil (M91.7, §88.7).
		# Ticks of 0.5 s here, 0.1 s on the other crude units.
		"ticks_per_frame": 1,
		"reboiler": true,
		# The pressure plant's overhead, loops and keys (M89.3), the drum's
		# pressure and the top's both on the panel (M90.2).
		"overhead": true,
		"pressure_loop": "column_pressure",
		"charge_loop": "charge_flow",
		"charge_pipe": "charge_line",
		"outlet_loop": "outlet_temperature",
		"furnace_step_mw": 5.0,
		"furnace_mw": [0.0, 40.0],
		"outlet_c": [330.0, 380.0],
		"feed_share": [0.5, 1.0],
		"water_c": [5.0, 65.0],
		"water_share": [0.0, 1.0],
		"reflux": [0.5, 15.0],
		"loop_flow": [0.0, 2.0],
		"loop_return_k": [-60.0, 60.0],
		"reboiler_mw": [0.0, 215.0],
		"range_ref": "§87.4, §88.7, §95",
	},
}

## Scripted timelines for the recorded runs, in ticks. Each is replayed with the
## same command text by `crates/godot-ext/tests/column_screen.rs`, which pins
## what it is there to show.
##
## crude: the furnace up to 30 MW at 600 heats the feed and flashes more of it;
## the reflux down to 1.5 at 1 500 (where M60's solve halted, §66.7) and the
## pumparounds to 150 % at 2 400 run as set; at 3 000 the pumparounds asked to
## 25 %, past the column's edge at that reflux, and the screen holds them and
## says the furnace at 22.5 MW or the reflux at 2.0 would free them (M67.3's
## region, §72.8).
const AUTO_CRUDE := {
	600: ["furnace_30"],
	1500: ["reflux_1.5"],
	2400: ["pumparounds_1.5"],
	3000: ["pumparounds_0.25"],
	3300: ["quit"],
}
## hot: the furnace to 70 MW at 600 and to 110 MW at 1 500 runs the reflux up
## past its setting of 2 and the condenser with it; the setting dropped to 0 at
## 2 400 changes nothing — the column runs at what its vapour floor needs.
const AUTO_HOT := {
	600: ["furnace_70"],
	1500: ["furnace_110"],
	2400: ["reflux_0"],
	3000: ["quit"],
}
## overheated: running above its setting from the start; set to 8 at 600, above
## what the floor needs, it runs as set.
const AUTO_OVERHEATED := {
	600: ["reflux_8"],
	1200: ["quit"],
}
## stripped: the steam valve wide open at 600 strips the bottom cooler; the
## pumparounds to 8 MW each at 1 500 take heat off the trays and the reflux
## falls with the condenser's load; the furnace to 65 MW at 2 400 flashes more
## of the feed and the reflux rises again; the pumparounds to 12 MW each at
## 3 300; at 3 400 the furnace asked down to 45 MW, where 12 MW of pumparound
## is past the column's edge — the screen holds it and says the pumparounds at
## 11 MW would free it (M67.4's region, §72.9).
const AUTO_STRIPPED := {
	600: ["steam_1.0"],
	1500: ["pumparounds_8mw"],
	2400: ["furnace_65"],
	3300: ["pumparounds_12mw"],
	3400: ["furnace_45"],
	3600: ["quit"],
}
## cold: the start-up (M66, §71.10). The furnace to 58 MW at 10; at 400 the
## reboiler key pressed with the pumparounds at 100 %, held (they must be at
## 50 % or less to hold it, §72.12); at 500 the pumparounds off, held (with the
## reboiler free, no pumparounds is past the table's edge from 50 MW, §72.12),
## so to 50 %, the reboiler key pressed (held at the duty it runs at less
## 2.5 MW), and the pumparounds off, held being inside `held_limits`; from 510
## the reboiler key pressed every 10 ticks (`WALKS`) — landing on zero on 821,
## the gas oil cut back meanwhile (to under 1 % at the walk's foot, 81 % by
## 2 700; M67.1, §72.6; before M67 the column declined the steps and landed
## near 2 320); at
## 1 005 (off the walk's ticks, so its message stays on screen) the steam key
## pressed down while the reboiler is held, and the screen holds it — measured
## to fail mid-walk (M67.5, §72.10; M66.4 pressed the furnace, which now runs).
const AUTO_COLD := {
	10: ["furnace_58"],
	400: ["reboiler_down"],
	500: ["pumparounds_0", "pumparounds_0.5", "reboiler_down", "pumparounds_0"],
	1005: ["steam_down"],
	2700: ["quit"],
}
## loops: the furnace to 30 MW at 600; the loops' flow to 150 % at 1 500 takes
## more heat off the trays; to 200 % at 2 400 runs two coolers at their
## capacity; their return 40 K warmer at 3 300 takes less off and frees them;
## the reflux down to 1.5 at 3 600 runs as set; at 3 900 the return key
## pressed to +60 K, past the column's edge at that reflux, and the screen
## holds it and says the reflux at 2.0 would free it (M72.6's region, §77.15).
const AUTO_LOOPS := {
	600: ["furnace_30"],
	1500: ["loops_flow_1.5"],
	2400: ["loops_flow_2"],
	3300: ["loops_return_40"],
	3600: ["reflux_1.5"],
	3900: ["loops_return_up"],
	4200: ["quit"],
}
## trays (M73.4, §78.11), the furnace at the file's 20 MW throughout: the
## reflux down to 1.5 at 600 starves the trays of vapour and the middle ones
## (3–8) weep; up to 6 at 1 500 the top four flood; to 10 at 2 400 all twelve
## flood and the column runs on, the drop it feeds back capped at flood
## (§78.9); back to 2 at 3 300, every tray inside its window. The loops' flow
## to 200 % at 3 600 and their return 20 K colder at 3 900 flood the trays
## their liquid runs down (9–12); the reflux to 1 at 4 200 leaves the top two
## weeping while 9 and 10 still flood. Their return to +40 K at 4 500 and every
## tray weeps; at 4 800 the return key pressed to +60 K, past the column's
## edge at that reflux: the screen holds it and says the reflux at 2.0 would
## free it (M73.4's region).
const AUTO_TRAYS := {
	600: ["reflux_1.5"],
	1500: ["reflux_6"],
	2400: ["reflux_10"],
	3300: ["reflux_2"],
	3600: ["loops_flow_2"],
	3900: ["loops_return_down"],
	4200: ["reflux_1"],
	4500: ["loops_return_40"],
	4800: ["loops_return_up"],
	5100: ["quit"],
}
## holdup (M74.4, §79.8), the tray plant holding liquid, its reboiler held
## from its first tick: the reflux up to 6 at 600 takes the distillate down at
## once while the drum's level dips, and four minutes on the drum is still
## climbing back; the reboiler held at 150 MW at 3 000 boils the base down
## until it reads dry, the reboiler throttled to what it can boil and the
## bottoms stopped; freed at 6 000 on its low base, the reboiler takes the
## base's level and the bottoms goes back to its share of the feed; the reflux
## down to 0.5 at 9 000 fills the drum — full, the distillate at its ceiling
## and the excess with it — and over the next minutes it comes back down.
const AUTO_HOLDUP := {
	600: ["reflux_6"],
	3000: ["reboiler_150"],
	6000: ["reboiler_free"],
	9000: ["reflux_0.5"],
	12000: ["quit"],
}
## overfill (M75.4, §80.7), the holding plant with a condenser that can run
## out and a relief to the flare: the drum's drain shut at 600 changes
## nothing while the drum holds its level; the cooling cut at 1 200 sends the
## pressure up from 1.8 bar, the relief lifting about a minute on and venting
## to the flare, the pressure held inside the valve's band; restored at 4 200,
## the condenser takes it back to 1.8 bar and the relief shuts; total reflux
## at 6 000 overloads the condenser more slowly — the relief lifts about
## seven and a half minutes on — and taken off at 12 000, the pressure falls
## back.
const AUTO_OVERFILL := {
	600: ["drain_shut"],
	1200: ["cooling_cut"],
	4200: ["cooling_back"],
	6000: ["total_reflux_on"],
	12000: ["total_reflux_off"],
	15000: ["quit"],
}
## pumps_grade (M86.5, §84.5), the holding plant's product pumps with its
## tanks at grade: the residue pump stopped at 600 cuts the bottoms to about
## half and the base climbs; started at 6 600, the bottoms runs above its flow,
## emptying the base; the kerosene pump stopped at 7 200 cuts the kerosene to
## about half, its rest raising the naphtha and the residue; started at 10 200.
const AUTO_PUMPS_GRADE := {
	600: ["pump_4"],
	6600: ["pump_4"],
	7200: ["pump_1"],
	10200: ["pump_1"],
	10800: ["quit"],
}
## pumps_lifted (M86.5, §84.5), the same with its tanks on high ground: the
## residue pump stopped at 600 stops the bottoms; the base is full about 20
## minutes on and the bottoms goes to slop; started at 13 800; the naphtha
## pump stopped at 14 400 stops the distillate and the drum climbs; started
## at 18 000.
const AUTO_PUMPS_LIFTED := {
	600: ["pump_4"],
	13800: ["pump_4"],
	14400: ["pump_0"],
	18000: ["pump_0"],
	18600: ["quit"],
}
## pressure (M89.3, §86.3), the overfill plant with its pressure from physics:
## the water 10 K warmer at 600, which the pressure loop holds by freeing
## tubes; 15 K warmer at 3 000, past its spare: every tube free and the
## pressure up to ~1.84 bar; back to 35 °C at 5 400 and the set; the water
## stopped at 7 200, the pressure to the relief about a minute on, restored at
## 8 400; the feed halved at 10 800 and the reboiler turned down to 72.5 MW,
## as an operator keeps the trays in their window (measured, §86.3: the full
## 86.7 MW on half the liquid floods tray 12, 65 MW and less weeps the
## middle trays), the furnace's loop bringing its firing down by itself; back
## to the full feed and reboiler at 16 800; the furnace's loop to MANUAL at
## 21 000 and the feed and reboiler turned down again, its outlet climbing
## toward 420 °C, the column's pressure still held.
const AUTO_PRESSURE := {
	600: ["water_c_45"],
	3000: ["water_c_50"],
	5400: ["water_c_35"],
	7200: ["water_share_0"],
	8400: ["water_share_1"],
	10800: ["feed_share_0.5", "reboiler_mw_72.5"],
	16800: ["feed_share_1", "reboiler_mw_86.7"],
	21000: ["outlet_manual", "feed_share_0.5", "reboiler_mw_72.5"],
	27000: ["quit"],
}
## overhead (M90.2, §87.2), the pressure plant measured at its reflux drum: the
## water 10 K warmer at 600, which the loop holds at the drum by freeing tubes;
## 15 K warmer at 3 000, past its spare, the drum and the top above it both up;
## back to 35 °C at 5 400; the water stopped at 7 200, the top to the relief
## about a minute on and the drum with it (a condenser that takes nothing
## draws no vapour down the line, so the line drops nothing), restored at
## 8 400; the feed halved at 10 800 and the reboiler turned down to 72.5 MW,
## less vapour up the overhead line and the gap between the top and the drum
## closing toward half — tray 12 flooding the first half minute, the column
## still refilling the light ends it vented; back to the full feed and
## reboiler at 16 800.
const AUTO_OVERHEAD := {
	600: ["water_c_45"],
	3000: ["water_c_50"],
	5400: ["water_c_35"],
	7200: ["water_share_0"],
	8400: ["water_share_1"],
	10800: ["feed_share_0.5", "reboiler_mw_72.5"],
	16800: ["feed_share_1", "reboiler_mw_86.7"],
	19800: ["quit"],
}
## joined (M91.6, §88.6), in ticks of 0.5 s: at 2 min the crude furnace's
## outlet goes up 20 K and the gas oil arrives hotter; the feed furnace's loop
## keeps it from the bed. Back at 12 min. At 22 min the feed is halved and the
## reboiler turned down with it, as the drum plant's story does: the gas oil
## and the charge halve, and the oil stays longer in the bed. All of it back at
## 42 min; at 52 min the crude turns light, 2 % of it gas, and the reflux drum's
## vent opens (M95.1, §94) and its loop holds the drum at 1.25 bar (M96, §95);
## at 62 min that target goes up to 1.40.
const AUTO_JOINED := {
	240: ["outlet_c_375"],
	1440: ["outlet_c_355"],
	2640: ["feed_share_0.5", "reboiler_mw_72.5"],
	5040: ["feed_share_1.0", "reboiler_mw_86.7"],
	6240: ["light_gas_2.0"],
	7440: ["vent_bar_1.4"],
	8640: ["quit"],
}
## The reboiler key pressed every `[2]` ticks from `[0]` to `[1]` on a timeline.
const WALKS := {"cold": [510, 2390, 10]}
const TIMELINES := {
	"crude": AUTO_CRUDE, "hot": AUTO_HOT, "overheated": AUTO_OVERHEATED, "stripped": AUTO_STRIPPED, "cold": AUTO_COLD,
	"loops": AUTO_LOOPS, "trays": AUTO_TRAYS, "holdup": AUTO_HOLDUP, "overfill": AUTO_OVERFILL,
	"pumps_grade": AUTO_PUMPS_GRADE, "pumps_lifted": AUTO_PUMPS_LIFTED, "pressure": AUTO_PRESSURE,
	"overhead": AUTO_OVERHEAD, "joined": AUTO_JOINED
}
const AUTO_SHOT_TICKS := {
	"crude": [600, 1500, 2400, 3000],
	"hot": [600, 1500, 2400, 3000],
	"overheated": [600, 1200],
	"stripped": [600, 1500, 2400, 3300],
	"cold": [500, 1005, 2000, 2400],
	"loops": [1500, 2400, 3300, 3900],
	"trays": [1500, 2400, 3300, 3900, 4500, 4800],
	"holdup": [1200, 3900, 6600, 9600, 11400],
	"overfill": [1800, 2400, 4800, 9600, 11400, 13800],
	"pumps_grade": [3000, 6000, 9000],
	"pumps_lifted": [6000, 13200, 17400],
	"pressure": [2400, 4800, 7800, 12000, 26400],
	"overhead": [2400, 4800, 7800, 16200],
	"joined": [200, 1400, 5000, 7400, 8600],
}
const PRINT_EVERY := 300

## Step sizes for the keys.
const DUTY_STEP_MW := 2.5
const REFLUX_STEP := 0.5
const PUMPAROUND_STEP := 0.25
## On a plant whose pumparounds start at zero the keys step every one by
## this much [MW], not by a share of a duty the file declares.
const PUMPAROUND_STEP_MW := 1.0
const STEAM_STEP := 0.05
## The loops' keys: their flow by this share of the file's, their return
## temperatures by this many kelvin.
const LOOP_FLOW_STEP := 0.25
const LOOP_RETURN_STEP_K := 20.0
const MAX_TICKS_PER_FRAME := 64
## The pressure plant's keys (M89.3): the water's inlet by this many kelvin,
## its flow and the feed by these shares of the file's, the furnace loop's
## setpoint by this many kelvin.
const WATER_STEP_K := 5.0
const WATER_STEP := 0.25
const FEED_STEP := 0.1
const OUTLET_STEP_K := 5.0
## The light gas in the crude [mass %] a press adds or takes (M95.1).
const LIGHT_GAS_STEP := 0.5
## The vent's target [bar] a press moves (M96).
const VENT_STEP_BAR := 0.05

## The one running plant (M84, demo/running.gd), and its simulator.
@onready var running: Node = Screen.running(get_tree())
@onready var sim: RefinerySim = running.sim
## The tick the plant stood at when this screen loaded or took it over.
var started_tick := 0

var plant_key := "crude"
var furnace_id := -1
var column_id := -1
var feed_pipe_id := -1
## The steam valve and its pipe into the bottom stage, -1 on a plant without.
var steam_valve_id := -1
var steam_pipe_id := -1
var draw_ids: Array = []
## The pumparounds' duties as the file declares them [W]: the 100 % the keys
## scale from.
var design_pumparounds: Array = []
## The loops' flows [kg/s] and return temperatures [K] as the file declares
## them: the 100 % and the 0 K the loop keys move from.
var design_loop_flows: Array = []
var design_loop_returns: Array = []
## The pressure plant's water [kg/s] and charge [kg/s] as the file declares
## them: the 100 % its keys move from (M89.3); 0 on every other plant.
var design_water := 0.0
var design_charge := 0.0
var charge_pipe_id := -1
## The crude's source, on a plant whose light gas is on a key (M95.1); else -1.
var crude_id := -1
## The reflux drum's vent to the flare, on a plant that has one; else -1.
var vent_pipe_id := -1
var snapshot: Dictionary = {}
## Each product's pump, top-down as the draws (M86.5), on a plant whose
## product lines have them on keys; else empty.
var pump_ids: Array = []
var halted := ""
var auto_run := false
var shots_dir := ""
## The plant's measured key region (M67.3, DESIGN §72.8), or empty where its
## keys are a box: the keys' names, each key's grid, and `allowed[i][j][k]`,
## "1" where the setting at grid indices i, j, k runs by every measured route.
var region := {}
var paused := false
var finished := false
var shooting := false
var ticks_per_frame := 1
var message := ""
var message_bad := false
## The reflux the column ran at last frame, to print a line when it parts from
## (or rejoins) its setting.
var seen_raised := false
## The wall time the last PRINT_EVERY ticks took [µs], tick and snapshot both:
## the screen's own cost, printed on the `t=` line.
var block_usec := 0
## The engine's cost a tick lately [ms], smoothed over about ten ticks: on the
## overhead plant the panel says when it runs slow (M90.2, §87.2; M90.3, §87.3, C42).
var tick_ms := 0.0
## The level chart's samples (M83), oldest first: [sample number, drum level
## %, base level %], one every LEVEL_SAMPLE_S of plant time; how many were
## taken since the load, and the plant time [s] the next is due at.
var level_samples: Array = []
var levels_taken := 0
var next_level_s := 0.0


func _ready() -> void:
	var options := Screen.arguments()
	auto_run = options["auto"]
	plant_key = options.get("plant", plant_key)
	shots_dir = options["shots"]
	plant_key = Screen.chosen_plant(get_tree(), plant_key)
	Screen.fit(get_window())
	if _took_over():
		return
	if not PLANTS.has(plant_key):
		_halt("no plant '%s' (crude | hot | overheated | stripped | cold | loops | trays | holdup | overfill | pumps_grade | pumps_lifted | pressure | overhead | joined)" % plant_key)
		return
	_load(plant_key)


## Load the plant `key` fresh, or (`fresh` false) take over the plant running,
## which is that plant (M84): the same names looked up, nothing loaded.
func _load(key: String, fresh: bool = true) -> void:
	plant_key = key
	halted = ""
	finished = false
	snapshot = {}
	seen_raised = false
	block_usec = 0
	level_samples = []
	levels_taken = 0
	next_level_s = 0.0
	var plant: Dictionary = PLANTS[key]
	ticks_per_frame = plant["ticks_per_frame"]

	var err = JSON.parse_string(running.load_scenario(plant["scenario"])) if fresh else null
	if err != null:
		_halt("load failed: %s" % err)
		return

	furnace_id = sim.node_id(plant["furnace"])
	column_id = sim.node_id("column")
	feed_pipe_id = sim.edge_id(plant["feed_pipe"])
	draw_ids = []
	for draw in plant["draws"]:
		draw_ids.append(sim.edge_id(draw[0]))
	pump_ids = []
	for pump in plant.get("product_pumps", []):
		pump_ids.append(sim.node_id(pump))
	steam_valve_id = sim.node_id(plant["steam_valve"]) if plant.has("steam_valve") else -1
	steam_pipe_id = sim.edge_id(plant["steam_pipe"]) if plant.has("steam_pipe") else -1
	charge_pipe_id = sim.edge_id(plant["charge_pipe"]) if plant.has("charge_pipe") else -1
	crude_id = sim.node_id(plant["crude"]) if plant.has("crude") else -1
	vent_pipe_id = sim.edge_id(plant["vent_pipe"]) if plant.has("vent_pipe") else -1
	var steam_missing := plant.has("steam_valve") and (steam_valve_id < 0 or steam_pipe_id < 0)
	if furnace_id < 0 or column_id < 0 or feed_pipe_id < 0 or draw_ids.has(-1) or pump_ids.has(-1) or steam_missing or (plant.has("crude") and (crude_id < 0 or vent_pipe_id < 0)):
		_halt("this scenario does not have the names the scene expects")
		return

	snapshot = JSON.parse_string(sim.snapshot_json())
	region = {}
	if plant.has("region"):
		region = JSON.parse_string(FileAccess.get_file_as_string(plant["region"]))
		if region == null:
			_halt("the plant's region %s does not read" % plant["region"])
			return
	# The design is the plant as it was loaded (M84): a screen taking the plant
	# over reads it there, so a duty moved since is not taken for the design.
	var now := snapshot
	if not running.as_loaded.is_empty():
		snapshot = running.as_loaded
	design_pumparounds = []
	for pumparound in _pumparounds():
		design_pumparounds.append(float(pumparound["duty"]))
	design_loop_flows = []
	design_loop_returns = []
	for pumparound_loop in _loop_settings():
		design_loop_flows.append(float(pumparound_loop["flow"]))
		design_loop_returns.append(float(pumparound_loop["return_temperature"]))
	var water = _condenser_declared().get("water_flow")
	design_water = float(water) if water != null else 0.0
	var charge := _loop("charge_loop")
	design_charge = float(charge["setpoint"]["kg_per_s"]) if not charge.is_empty() else 0.0
	snapshot = now
	started_tick = sim.tick_index()
	if fresh:
		# What the plant is there to show, its file's description (M87).
		_say(Screen.description(plant["scenario"]), false)
		print("column: loaded %s" % plant["scenario"])
	else:
		_say("took over %s as it stands, t = %.1f s   (I: about this plant)" % [plant["scenario"], float(snapshot["sim_time"])], false)
		print("column: took over %s at tick %d" % [plant["scenario"], started_tick])
	queue_redraw()


func _physics_process(_delta: float) -> void:
	if halted != "" or paused or finished or shooting:
		return
	for i in ticks_per_frame:
		if not _step():
			return
	queue_redraw()


## One engine tick, then the scripted timeline for it. False when the scene must
## stop ticking this frame.
func _step() -> bool:
	var started := Time.get_ticks_usec()
	var err = JSON.parse_string(sim.tick())
	if err != null:
		# The engine's own reason — past the safe range it names the settings
		# the column could not settle at (§65.9).
		_halt("tick %d: %s" % [sim.tick_index(), err["message"]])
		return false
	snapshot = JSON.parse_string(sim.snapshot_json())
	block_usec += Time.get_ticks_usec() - started
	tick_ms = lerpf(tick_ms, (Time.get_ticks_usec() - started) / 1000.0, 0.1)
	var tick := sim.tick_index()
	if Screen.enter_due(started_tick, tick):
		_to_map()
		return false
	if Screen.escape_due(started_tick, tick):
		Screen.to_menu(get_tree())
		return false
	_sample_levels()
	_report_events(tick)

	if not auto_run:
		return true
	if tick % PRINT_EVERY == 0:
		print("%s  [%.1f ms/tick]" % [_readout(tick), block_usec / 1000.0 / PRINT_EVERY])
		block_usec = 0
	var timeline: Dictionary = TIMELINES[plant_key]
	if timeline.has(tick):
		for action in timeline[tick]:
			if action == "quit":
				finished = true
				get_tree().quit()
				return false
			_do(action)
	if WALKS.has(plant_key):
		var walk: Array = WALKS[plant_key]
		if tick >= walk[0] and tick <= walk[1] and (tick - walk[0]) % walk[2] == 0 and _mw("reboiler_w") > 0.0:
			_do("reboiler_down")
	if shots_dir != "" and tick in AUTO_SHOT_TICKS[plant_key]:
		_shoot(tick)
		return false
	return true


## On a plant with a level chart, the drum's and base's levels once every
## LEVEL_SAMPLE_S of plant time, the last LEVEL_SAMPLES kept.
func _sample_levels() -> void:
	if not PLANTS[plant_key].get("level_chart", false) or _holdup().is_empty():
		return
	var now := float(snapshot["sim_time"])
	if now + 1.0e-6 < next_level_s:
		return
	while next_level_s <= now + 1.0e-6:
		next_level_s += LEVEL_SAMPLE_S
	var holdup := _holdup()
	level_samples.append([levels_taken, float(holdup["drum_level"]) * 100.0, float(holdup["base_level"]) * 100.0])
	levels_taken += 1
	if level_samples.size() > LEVEL_SAMPLES:
		level_samples.pop_front()


## A line when the column starts or stops running above its reflux setting.
## A held column has no setting to part from: its reflux is a result.
func _report_events(tick: int) -> void:
	var raised := _raised()
	if raised != seen_raised:
		print(
			"column: t=%d  reflux %s (set %.2f, ran %.3f)"
			% [tick, "RAISED above its setting" if raised else "back at its setting", _reflux_set(), _reflux_ran()]
		)
	seen_raised = raised


func _shoot(tick: int) -> void:
	shooting = true
	queue_redraw()
	await Screen.shoot(self, "column", "%s/column_%s_t%04d.png" % [shots_dir, plant_key, tick])
	shooting = false


func _input(event: InputEvent) -> void:
	if not (event is InputEventKey and event.pressed and not event.echo):
		return
	match event.keycode:
		KEY_1:
			_load("crude")
		KEY_2:
			_load("hot")
		KEY_3:
			_load("overheated")
		KEY_4:
			_load("stripped")
		KEY_5:
			_load("cold")
		KEY_6:
			_load("loops")
		KEY_7:
			_load("trays")
		KEY_8:
			_load("holdup")
		KEY_9:
			_load("overfill")
		KEY_0:
			_load("pumps_grade")
		KEY_MINUS:
			_load("pumps_lifted")
		KEY_EQUAL:
			_load("pressure")
		KEY_BACKSLASH:
			_load("overhead")
		KEY_K:
			_load("joined")
		KEY_O:
			_do("water_warmer")
		KEY_L:
			_do("water_colder")
		KEY_U:
			_do("water_more")
		KEY_J:
			_do("water_less")
		KEY_A:
			_do("feed_up")
		KEY_Z:
			_do("feed_down")
		KEY_N:
			_do("crude_lighter")
		KEY_B:
			_do("crude_heavier")
		KEY_PERIOD:
			_do("vent_higher")
		KEY_COMMA:
			_do("vent_lower")
		KEY_M:
			_do("pressure_auto" if _loop_manual("pressure_loop") else "pressure_manual")
		KEY_H:
			_do("outlet_auto" if _loop_manual("outlet_loop") else "outlet_manual")
		KEY_F1:
			_do("pump_0")
		KEY_F2:
			_do("pump_1")
		KEY_F3:
			_do("pump_2")
		KEY_F4:
			_do("pump_3")
		KEY_F5:
			_do("pump_4")
		KEY_ENTER, KEY_KP_ENTER:
			_to_map()
			return
		KEY_ESCAPE:
			Screen.to_menu(get_tree())
			return
		KEY_I:
			_say(Screen.description(PLANTS[plant_key]["scenario"]), false)
		KEY_F11:
			Screen.toggle_fullscreen(get_window())
		KEY_SPACE:
			paused = not paused
		KEY_BRACKETLEFT:
			ticks_per_frame = maxi(1, ticks_per_frame / 2)
		KEY_BRACKETRIGHT:
			ticks_per_frame = mini(MAX_TICKS_PER_FRAME, ticks_per_frame * 2)
		KEY_UP:
			_do("furnace_up")
		KEY_DOWN:
			_do("furnace_down")
		KEY_W:
			_do("reflux_up")
		KEY_S:
			_do("reflux_down")
		# On the loop plant E/D move the loops' flow and R/F their return
		# temperatures; it has neither pumparound duties nor a steam valve.
		KEY_E:
			_do("loops_flow_up" if _has_loops() else "pumparounds_up")
		KEY_D:
			_do("loops_flow_down" if _has_loops() else "pumparounds_down")
		KEY_R:
			_do("loops_return_up" if _has_loops() else "steam_up")
		KEY_F:
			_do("loops_return_down" if _has_loops() else "steam_down")
		KEY_T:
			_do("reboiler_up")
		KEY_G:
			_do("reboiler_down")
		KEY_Y:
			_do("reboiler_free")
		KEY_C:
			_do("cooling_back" if _coolant_lost() else "cooling_cut")
		KEY_X:
			_do("total_reflux_off" if _total_reflux() else "total_reflux_on")
		KEY_V:
			_do("drain_open" if _drain_shut() else "drain_shut")
	queue_redraw()


# --------------------------------------------------------------- commands

## Every action the keys and the timelines share. A key that would leave the
## plant's safe range is held at its edge and says so; nothing is sent.
func _do(action: String) -> void:
	var plant: Dictionary = PLANTS[plant_key]
	# The pressure plant's timeline settings (M89.3): a value after the name.
	if action.begins_with("water_c_"):
		_set_water_c(float(action.substr(8)))
		return
	if action.begins_with("outlet_c_"):
		_set_outlet_c(float(action.substr(9)))
		return
	if action.begins_with("water_share_"):
		_set_water_share(float(action.substr(12)))
		return
	if action.begins_with("light_gas_"):
		_set_light_gas(float(action.substr(10)))
		return
	if action.begins_with("vent_bar_"):
		_set_vent_bar(float(action.substr(9)))
		return
	if action.begins_with("feed_share_"):
		_set_feed_share(float(action.substr(11)))
		return
	# The reboiler held at a duty [MW]: the timeline turns it down with the
	# feed, as an operator does — the same heat on half the liquid floods the
	# bottom tray, half the heat weeps the middle ones (§86.3).
	if action.begins_with("reboiler_mw_"):
		var duty := float(action.substr(12))
		_send("hold the reboiler at %.1f MW" % duty, {"cmd": "set_reboiler_duty", "node": column_id, "duty": duty * 1.0e6})
		return
	match action:
		"furnace_up", "furnace_down":
			# On a plant whose furnace is on its outlet loop (M89.3), in AUTO
			# the keys move the loop's setpoint: the engine refuses a duty the
			# loop would overwrite. In MANUAL they move the firing by hand.
			if plant.has("outlet_loop") and not _loop_manual("outlet_loop"):
				var setpoint := float(_loop("outlet_loop")["setpoint"]["k"]) - 273.15
				_set_outlet_c(setpoint + (OUTLET_STEP_K if action == "furnace_up" else -OUTLET_STEP_K))
				return
			var size: float = plant.get("furnace_step_mw", DUTY_STEP_MW)
			var step := size if action == "furnace_up" else -size
			_set_furnace_mw(_grid_step("furnace", _duty_w() / 1.0e6, step))
		"furnace_30":
			_set_furnace_mw(30.0)
		"furnace_58":
			_set_furnace_mw(58.0)
		"furnace_70":
			_set_furnace_mw(70.0)
		"furnace_65":
			_set_furnace_mw(65.0)
		"furnace_45":
			_set_furnace_mw(45.0)
		"furnace_110":
			_set_furnace_mw(110.0)
		"reflux_up", "reflux_down":
			if not plant.has("reflux"):
				# A held column holding liquid still runs at its reflux setting
				# (§79.1): only one holding none makes the reflux a result.
				if _reflux_is_result():
					_say("the reflux is a result on this column: its reboiler is held at %.1f MW, so the heat the feed brings sets it" % _mw("reboiler_w"), true)
				else:
					_say("the reflux stays at its declared %.1f on this plant: its keys' range is not measured (DESIGN %s)" % [_reflux_set(), plant["range_ref"]], true)
				return
			var step := REFLUX_STEP if action == "reflux_up" else -REFLUX_STEP
			_set_reflux(_reflux_set() + step)
		"reflux_0":
			_set_reflux(0.0)
		"reflux_0.5":
			_set_reflux(0.5)
		"reflux_1":
			_set_reflux(1.0)
		"reflux_1.5":
			_set_reflux(1.5)
		"reflux_2":
			_set_reflux(2.0)
		"reflux_8":
			_set_reflux(8.0)
		"reflux_6":
			_set_reflux(6.0)
		"reflux_10":
			_set_reflux(10.0)
		"pumparounds_up", "pumparounds_down":
			var up := action == "pumparounds_up"
			if plant.has("pumparound_mw"):
				_set_pumparound_mw(_pumparound_mw() + (PUMPAROUND_STEP_MW if up else -PUMPAROUND_STEP_MW))
			else:
				_set_pumparounds(_pumparound_scale() + (PUMPAROUND_STEP if up else -PUMPAROUND_STEP))
		"pumparounds_1.5":
			_set_pumparounds(1.5)
		"pumparounds_0":
			_set_pumparounds(0.0)
		"pumparounds_0.25":
			_set_pumparounds(0.25)
		"pumparounds_0.5":
			_set_pumparounds(0.5)
		"pumparounds_8mw":
			_set_pumparound_mw(8.0)
		"pumparounds_12mw":
			_set_pumparound_mw(12.0)
		"steam_up", "steam_down":
			if steam_valve_id < 0:
				_say("this column has no steam valve", true)
				return
			_set_steam(snappedf(_steam_opening() + (STEAM_STEP if action == "steam_up" else -STEAM_STEP), STEAM_STEP))
		"steam_1.0":
			_set_steam(1.0)
		"loops_flow_1.5":
			_set_loops_flow(1.5)
		"loops_flow_2":
			_set_loops_flow(2.0)
		"loops_return_40":
			_set_loops_return(40.0)
		"loops_flow_up", "loops_flow_down":
			_set_loops_flow(_loops_flow_share() + (LOOP_FLOW_STEP if action == "loops_flow_up" else -LOOP_FLOW_STEP))
		"loops_return_up", "loops_return_down":
			_set_loops_return(_loops_return_k() + (LOOP_RETURN_STEP_K if action == "loops_return_up" else -LOOP_RETURN_STEP_K))
		"reboiler_up", "reboiler_down":
			if not plant.has("reboiler"):
				_say("this plant's reboiler is not on a key", true)
				return
			# From the duty it RUNS at, so a walk follows the feed (§71.3); on a
			# column that holds liquid, held, from its hold — a dry base
			# throttles what it runs at, and a step from that would lower it.
			var running := _mw("reboiler_w")
			if _holds_liquid() and _held():
				running = _held_mw()
			var target := running + DUTY_STEP_MW if action == "reboiler_up" else maxf(0.0, running - DUTY_STEP_MW)
			if action == "reboiler_down" and running <= 0.0:
				_hold("reboiler", "0.0 MW")
				return
			if not _held() and _hold_refused():
				return
			# A plant whose held reboiler has a measured range (M74.4): the
			# press is held at its edge, as the other keys' are.
			if plant.has("reboiler_mw"):
				var limits: Array = plant["reboiler_mw"]
				var clamped := clampf(target, limits[0], limits[1])
				if not is_equal_approx(clamped, target) and _held() and is_equal_approx(clamped, _held_mw()):
					_hold("reboiler", "%.1f MW" % clamped)
					return
				target = clamped
			_send("hold the reboiler at %.1f MW" % target, {"cmd": "set_reboiler_duty", "node": column_id, "duty": target * 1.0e6})
		"reboiler_150":
			_send("hold the reboiler at 150.0 MW", {"cmd": "set_reboiler_duty", "node": column_id, "duty": 150.0e6})
		"reboiler_free":
			if not plant.has("reboiler"):
				_say("this plant's reboiler is not on a key", true)
				return
			if _free_holds():
				return
			var freed := "free the reboiler: it closes the column at the reflux of %.1f" % _reflux_set()
			if _holds_liquid():
				freed = "free the reboiler: it holds the base's level, the bottoms at its share of the feed"
			_send(freed, {"cmd": "set_reboiler_duty", "node": column_id, "duty": null})
		# The overhead's keys (M75.4): on a plant whose condenser is a limit;
		# elsewhere the engine's own refusal says why. On the pump plants
		# they are sent, untested (§84.7).
		"cooling_cut":
			_send("cut the condenser's cooling water: it condenses nothing", {"cmd": "set_condenser_cooling", "node": column_id, "on": false})
		"cooling_back":
			_send("restore the condenser's cooling water", {"cmd": "set_condenser_cooling", "node": column_id, "on": true})
		"total_reflux_on":
			_send("total reflux: the distillate shut, all the drum's liquid back to the column", {"cmd": "set_total_reflux", "node": column_id, "on": true})
		"total_reflux_off":
			_send("off total reflux: the products open again", {"cmd": "set_total_reflux", "node": column_id, "on": false})
		"drain_shut":
			_send("shut the drum's drain to slop: past full it backs up into the condenser", {"cmd": "set_slop_drain", "node": column_id, "open": false})
		"drain_open":
			_send("open the drum's drain to slop", {"cmd": "set_slop_drain", "node": column_id, "open": true})
		# The pressure plant's keys (M89.3, §86.3): its water, its feed, its
		# loops' modes; on a plant without them, each says so.
		"water_warmer", "water_colder":
			_set_water_c(_water_c() + (WATER_STEP_K if action == "water_warmer" else -WATER_STEP_K))
		"water_more", "water_less":
			_set_water_share(snappedf(_water_share() + (WATER_STEP if action == "water_more" else -WATER_STEP), WATER_STEP))
		"feed_up", "feed_down":
			_set_feed_share(snappedf(_feed_share() + (FEED_STEP if action == "feed_up" else -FEED_STEP), FEED_STEP))
		"crude_lighter", "crude_heavier":
			_set_light_gas(snappedf(_light_gas_pct() + (LIGHT_GAS_STEP if action == "crude_lighter" else -LIGHT_GAS_STEP), LIGHT_GAS_STEP))
		"vent_higher", "vent_lower":
			var vent := _loop("vent_loop")
			var target := float(vent["setpoint"]["pa"]) / 1.0e5 if not vent.is_empty() else 0.0
			_set_vent_bar(snappedf(target + (VENT_STEP_BAR if action == "vent_higher" else -VENT_STEP_BAR), VENT_STEP_BAR))
		"pressure_manual", "pressure_auto":
			_set_loop_mode("pressure_loop", "manual" if action == "pressure_manual" else "auto")
		"outlet_manual", "outlet_auto":
			_set_loop_mode("outlet_loop", "manual" if action == "outlet_manual" else "auto")
		# A product's pump stopped or started (M86.5, §84.5), top-down as the
		# draws: F1 the naphtha's … F5 the residue's.
		"pump_0", "pump_1", "pump_2", "pump_3", "pump_4":
			var i := int(action.substr(5))
			if pump_ids.is_empty():
				_say("this plant's product lines have no pumps on keys", true)
				return
			var on := not _pump_on(i)
			var product: String = plant["draws"][i][1]
			var what := "start the %s pump" % product if on else "stop the %s pump: what its line cannot take stays in the column" % product
			_send(what, {"cmd": "set_pump_on", "node": int(pump_ids[i]), "on": on})


## On a plant whose reboiler is on a key, while it is held: the presses past
## what was measured to run held are held by the screen (§71.11, measured
## again by M67.5, §72.10) — the column runs on its edge through the walk, and
## a decline protects only the reboiler's own commands. True when `what` was
## held.
func _held_back(what: String, raises_edge: bool, why: String = "it could take the column past its edge") -> bool:
	if not (PLANTS[plant_key].has("reboiler") and _held() and raises_edge):
		return false
	var text := "%s %s while the reboiler is held: %s (Y frees it)" % [what, "stay" if what == "the pumparounds" else "stays", why]
	_say(text, true)
	if auto_run:
		print("column: t=%d  HELD: %s" % [sim.tick_index(), text])
	return true


## Holding a free reboiler (§72.12): the keys must stand where the column was
## measured to run held, or the press is held and names what to move. True
## when it was held.
func _hold_refused() -> bool:
	var needs: PackedStringArray = []
	var lowest := _held_limit("furnace_min", -INF)
	if _duty_w() / 1.0e6 < lowest - 1e-9:
		needs.append("the furnace at %.1f MW or more" % lowest)
	var most := _held_limit("pumparounds_max", INF)
	if _pumparound_scale() > most + 1e-9:
		needs.append("the pumparounds at %.0f %% or less" % (most * 100.0))
	if needs.is_empty():
		return false
	var text := "the reboiler stays free: it was measured to run held only with %s (DESIGN %s)" % [" and ".join(needs), PLANTS[plant_key]["range_ref"]]
	_say(text, true)
	if auto_run:
		print("column: t=%d  HELD: %s" % [sim.tick_index(), text])
	return true


## A plant's measured limit on a key while its reboiler is held (M67.5).
func _held_limit(name: String, otherwise: float) -> float:
	return float(PLANTS[plant_key].get("held_limits", {}).get(name, otherwise))


func _set_furnace_mw(megawatts: float) -> void:
	# Held only going down past the measured limit: up, or back toward it,
	# moves the column away from its edge.
	var lowest := _held_limit("furnace_min", -INF)
	var lower := megawatts < _duty_w() / 1.0e6 and megawatts < lowest
	if _held_back("the furnace", lower, "under %.1f MW it was not measured to run held" % lowest):
		return
	if _region_applies():
		if not _region_holds("furnace", megawatts):
			_send("fire the furnace at %.1f MW" % megawatts, {"cmd": "set_furnace_duty", "node": furnace_id, "duty": megawatts * 1.0e6})
		return
	var limits: Array = PLANTS[plant_key]["furnace_mw"]
	var held := clampf(megawatts, limits[0], limits[1])
	if not is_equal_approx(held, megawatts) and is_equal_approx(held, _duty_w() / 1.0e6):
		_hold("furnace", "%.1f MW" % held)
		return
	_send("fire the furnace at %.1f MW" % held, {"cmd": "set_furnace_duty", "node": furnace_id, "duty": held * 1.0e6})


## The pressure plant's handles (M89.3, §86.3), each held at its key range's
## edge as every key is, the engine's own answer on screen.
func _set_water_c(celsius: float) -> void:
	if design_water <= 0.0:
		_say("this plant's condenser has no cooling water on a key", true)
		return
	var limits: Array = PLANTS[plant_key]["water_c"]
	var held := clampf(celsius, limits[0], limits[1])
	if not is_equal_approx(held, celsius) and is_equal_approx(held, _water_c()):
		_hold("the cooling water", "%.0f °C" % held)
		return
	_send("the cooling water in at %.0f °C" % held, {"cmd": "set_cooling_water_inlet", "node": column_id, "temperature": held + 273.15})


func _set_water_share(share: float) -> void:
	if design_water <= 0.0:
		_say("this plant's condenser has no cooling water on a key", true)
		return
	var limits: Array = PLANTS[plant_key]["water_share"]
	var held := clampf(share, limits[0], limits[1])
	if not is_equal_approx(held, share) and is_equal_approx(held, _water_share()):
		_hold("the cooling water", "%.0f %%" % (held * 100.0))
		return
	var what := "the cooling water at %.0f %% (%.0f kg/s)" % [held * 100.0, held * design_water]
	if held <= 0.0:
		what = "the cooling water stopped: its condenser condenses nothing"
	_send(what, {"cmd": "set_cooling_water_flow", "node": column_id, "flow": held * design_water})


## The crude's light gas (M95.1, §94), its cuts keeping their proportions.
func _set_light_gas(percent: float) -> void:
	if crude_id < 0:
		_say("this plant's crude is not on a key", true)
		return
	var limits: Array = PLANTS[plant_key]["light_gas_pct"]
	var held := clampf(percent, limits[0], limits[1])
	if not is_equal_approx(held, percent) and is_equal_approx(held, _light_gas_pct()):
		_hold("the crude's light gas", "%.1f %%" % held)
		return
	var now: Array = _node(crude_id)["kind"]["composition"]["mass_fractions"]
	var gas := _light_gas_index()
	var fractions := []
	for c in now.size():
		fractions.append(held / 100.0 if c == gas else float(now[c]) / (1.0 - float(now[gas])) * (1.0 - held / 100.0))
	_send("light gas in the crude: %.1f %% of its mass" % held, {"cmd": "set_source_composition", "node": crude_id, "composition": {"mass_fractions": fractions}})


func _set_feed_share(share: float) -> void:
	var charge := _loop("charge_loop")
	if charge.is_empty():
		_say("this plant's feed is not on a loop", true)
		return
	var limits: Array = PLANTS[plant_key]["feed_share"]
	var held := clampf(share, limits[0], limits[1])
	if not is_equal_approx(held, share) and is_equal_approx(held, _feed_share()):
		_hold("the feed", "%.0f %%" % (held * 100.0))
		return
	_send(
		"the feed to %.0f %% (%.1f kg/s): its loop moves the feed valve" % [held * 100.0, held * design_charge],
		{"cmd": "set_setpoint", "loop_id": int(charge["id"]), "value": {"variable": "flow", "kg_per_s": held * design_charge}}
	)


## The pressure the drum's vent holds when the condenser cannot (M96, §95).
func _set_vent_bar(bar: float) -> void:
	var vent := _loop("vent_loop")
	if vent.is_empty():
		_say("this plant's drum has no vent on a pressure loop", true)
		return
	var limits: Array = PLANTS[plant_key]["vent_bar"]
	var held := clampf(bar, limits[0], limits[1])
	if not is_equal_approx(held, bar) and is_equal_approx(held, float(vent["setpoint"]["pa"]) / 1.0e5):
		_hold("the vent's target", "%.2f bar" % held)
		return
	_send(
		"the vent's loop to hold the drum at %.2f bar once the condenser cannot" % held,
		{"cmd": "set_setpoint", "loop_id": int(vent["id"]), "value": {"variable": "pressure", "pa": roundf(held * 1.0e5)}}
	)


func _set_outlet_c(celsius: float) -> void:
	var outlet := _loop("outlet_loop")
	var limits: Array = PLANTS[plant_key]["outlet_c"]
	var held := clampf(celsius, limits[0], limits[1])
	var now := float(outlet["setpoint"]["k"]) - 273.15
	if not is_equal_approx(held, celsius) and is_equal_approx(held, now):
		_hold("the furnace's outlet setpoint", "%.0f °C" % held)
		return
	_send(
		"the furnace's loop to hold its outlet at %.0f °C" % held,
		{"cmd": "set_setpoint", "loop_id": int(outlet["id"]), "value": {"variable": "temperature", "k": held + 273.15}}
	)


func _set_loop_mode(key: String, mode: String) -> void:
	var control := _loop(key)
	if control.is_empty():
		_say("this plant has no such loop on a key", true)
		return
	var what := ""
	match [key, mode]:
		["pressure_loop", "manual"]:
			var cold := "untested on cold water: a vacuum, %s" % PLANTS[plant_key]["range_ref"]
			if _condenser_ran().get("make_up_gas") is Dictionary:
				cold = "on cold water nitrogen holds it out of a vacuum, §92"
			what = "the pressure loop to MANUAL: its condenser's tubes held %.0f %% free (%s)" % [float(control["output"]) * 100.0, cold]
		["pressure_loop", "auto"]:
			what = "the pressure loop to AUTO: it takes the tubes from where they stand"
		["outlet_loop", "manual"]:
			what = "the furnace's loop to MANUAL: its firing held at %.1f MW (Up/Down move it)" % (_duty_w() / 1.0e6)
		["outlet_loop", "auto"]:
			what = "the furnace's loop to AUTO: it holds its outlet at %.0f °C again" % (float(control["setpoint"]["k"]) - 273.15)
	_send(what, {"cmd": "set_controller_mode", "loop_id": int(control["id"]), "mode": mode})


func _set_reflux(ratio: float) -> void:
	if _region_applies():
		if not _region_holds("reflux", ratio):
			_send("set the reflux ratio to %.1f" % ratio, {"cmd": "set_reflux_ratio", "node": column_id, "reflux_ratio": ratio})
		return
	var limits: Array = PLANTS[plant_key]["reflux"]
	var held := clampf(ratio, limits[0], limits[1])
	if not is_equal_approx(held, ratio) and is_equal_approx(held, _reflux_set()):
		_hold("reflux", "%.1f" % held)
		return
	_send("set the reflux ratio to %.1f" % held, {"cmd": "set_reflux_ratio", "node": column_id, "reflux_ratio": held})


## Every pumparound to `scale` times the duty its file declares.
func _set_pumparounds(scale: float) -> void:
	if design_pumparounds.is_empty():
		_say("this column has no pumparounds", true)
		return
	var most := _held_limit("pumparounds_max", INF)
	var more := scale > _pumparound_scale() + 1e-9 and scale > most + 1e-9
	if _held_back("the pumparounds", more, "past %.0f %% the column cannot run held" % (most * 100.0)):
		return
	var limits: Array = PLANTS[plant_key]["pumparounds"]
	var held := clampf(scale, limits[0], limits[1])
	if _region_applies():
		if _region_holds("pa", scale):
			return
		held = scale
	elif not is_equal_approx(held, scale) and is_equal_approx(held, _pumparound_scale()):
		_hold("pumparounds", "%.0f %%" % (held * 100.0))
		return
	for i in design_pumparounds.size():
		_send(
			"pumparound on stage %d to %.1f MW" % [int(_pumparounds()[i]["stage"]), float(design_pumparounds[i]) * held / 1.0e6],
			{"cmd": "set_pumparound_duty", "node": column_id, "pumparound": i, "duty": float(design_pumparounds[i]) * held}
		)


## Every pumparound to `megawatts`, on a plant whose keys step them together
## in MW (its file declares them at zero).
func _set_pumparound_mw(megawatts: float) -> void:
	var limits: Array = PLANTS[plant_key]["pumparound_mw"]
	var held := clampf(megawatts, limits[0], limits[1])
	if _region_applies():
		if _region_holds("pa_mw", megawatts):
			return
		held = megawatts
	elif not is_equal_approx(held, megawatts) and is_equal_approx(held, _pumparound_mw()):
		_hold("pumparounds", "%.1f MW each" % held)
		return
	for i in _pumparounds().size():
		_send(
			"pumparound on stage %d to %.1f MW" % [int(_pumparounds()[i]["stage"]), held],
			{"cmd": "set_pumparound_duty", "node": column_id, "pumparound": i, "duty": held * 1.0e6}
		)


## The stripping steam's valve to `opening` (0–1).
func _set_steam(opening: float) -> void:
	if _held_back("the steam valve", opening < _steam_opening()):
		return
	var limits: Array = PLANTS[plant_key]["steam"]
	var held := clampf(opening, limits[0], limits[1])
	if _region_applies():
		if _region_holds("steam", opening):
			return
		held = opening
	elif not is_equal_approx(held, opening) and is_equal_approx(held, _steam_opening()):
		_hold("steam valve", "%.0f %%" % (held * 100.0))
		return
	_send("open the steam valve to %.0f %%" % (held * 100.0), {"cmd": "set_valve_opening", "node": steam_valve_id, "opening": held})


## Every loop's flow to `share` of the flow its file declares (M72.6): the
## heat each takes out is the column's result.
func _set_loops_flow(share: float) -> void:
	if not _has_loops():
		_say("this column has no pumparound loops", true)
		return
	var limits: Array = PLANTS[plant_key]["loop_flow"]
	var held := clampf(share, limits[0], limits[1])
	if _region_applies():
		if _region_holds("flow", share):
			return
		held = share
	elif not is_equal_approx(held, share) and is_equal_approx(held, _loops_flow_share()):
		_hold("the loops' flow", "%.0f %%" % (held * 100.0))
		return
	for i in design_loop_flows.size():
		_send(
			"loop %s to %.1f kg/s" % [_loop_name(i), float(design_loop_flows[i]) * held],
			{"cmd": "set_loop_flow", "node": column_id, "pumparound_loop": i, "flow": float(design_loop_flows[i]) * held}
		)


## Every loop's return temperature `kelvin` from the one its file declares
## (M72.6): its cooler takes out what that needs, up to its capacity.
func _set_loops_return(kelvin: float) -> void:
	if not _has_loops():
		_say("this column has no pumparound loops", true)
		return
	var limits: Array = PLANTS[plant_key]["loop_return_k"]
	var held := clampf(kelvin, limits[0], limits[1])
	if _region_applies():
		if _region_holds("ret", kelvin):
			return
		held = kelvin
	elif not is_equal_approx(held, kelvin) and is_equal_approx(held, _loops_return_k()):
		_hold("the loops' return temperatures", "%+.0f K" % held)
		return
	for i in design_loop_returns.size():
		var target := float(design_loop_returns[i]) + held
		_send(
			"loop %s to return at %s" % [_loop_name(i), _c(target)],
			{"cmd": "set_loop_return_temperature", "node": column_id, "pumparound_loop": i, "temperature": target}
		)


## The screen's own refusal: the key is at the edge of the safe range.
func _hold(what: String, at: String) -> void:
	var ref: String = PLANTS[plant_key].get("range_ref", "§65.9, §66.7")
	var edge := "the edge of this plant's safe range"
	if _untested():
		edge = "the edge of its keys' range, the holding plant's, not tested on this one"
	var text := "%s stays at %s — %s (DESIGN %s)" % [what, at, edge, ref]
	_say(text, true)
	if auto_run:
		print("column: t=%d  HELD: %s" % [sim.tick_index(), text])


## What the region's keys are called on screen, and how their settings read.
const KEY_WORDS := {
	"furnace": "the furnace",
	"reflux": "the reflux",
	"pa": "the pumparounds",
	"pa_mw": "the pumparounds",
	"steam": "the steam valve",
	"flow": "the loops' flow",
	"ret": "the loops' return temperatures",
}


func _stays(key: String) -> String:
	return "stay" if key in ["pa", "pa_mw", "ret"] else "stays"


func _key_text(key: String, value: float) -> String:
	match key:
		"furnace":
			return "%.1f MW" % value
		"reflux":
			return "%.1f" % value
		"pa", "steam", "flow":
			return "%.0f %%" % (value * 100.0)
		"pa_mw":
			return "%.1f MW each" % value
		"ret":
			return "%+.0f K" % value
	return str(value)


## A region key's setting as the plant holds it now (the snapshot, refreshed
## after every command sent, so two presses in one frame see the first).
func _key_value(key: String) -> float:
	match key:
		"furnace":
			return _duty_w() / 1.0e6
		"reflux":
			return _reflux_set()
		"pa":
			return _pumparound_scale()
		"pa_mw":
			return _pumparound_mw()
		"steam":
			return _steam_opening()
		"flow":
			return _loops_flow_share()
		"ret":
			return _loops_return_k()
	return 0.0


func _key_values() -> Dictionary:
	var values := {}
	for key in region["keys"]:
		values[key] = _key_value(key)
	return values


## The grid indices a setting sits on: one where it is on the grid, the two
## either side where it falls between (a file's 58 MW on a 2.5 MW grid), none
## outside the grid.
func _grid_at(key: String, value: float) -> Array:
	var grid: Array = region["grid"][key]
	for i in grid.size():
		if absf(float(grid[i]) - value) < 1e-6:
			return [i]
	for i in grid.size() - 1:
		if value > float(grid[i]) and value < float(grid[i + 1]):
			return [i, i + 1]
	return []


## A key's next setting a step up or down: on the region's grid, so a setting
## between two of its points (the file's) moves to the nearer one that way.
func _grid_step(key: String, value: float, step: float) -> float:
	if region.is_empty() or not region["grid"].has(key):
		return value + step
	var at := _grid_at(key, value)
	var grid: Array = region["grid"][key]
	if at.size() == 2:
		return float(grid[at[1]]) if step > 0.0 else float(grid[at[0]])
	return value + step


## Whether the region judges a press now: on a plant whose reboiler is on a
## key, its region is the column free (M67.5); held, `held_limits` judge.
func _region_applies() -> bool:
	return not region.is_empty() and not (PLANTS[plant_key].has("held_limits") and _held())


## Whether the region allows the keys at `values`: every grid setting around
## them runs by every measured route (§72.8). `allowed` nests one list per key
## but the last, whose settings are a string — three keys or four (M72.6).
func _region_allows(values: Dictionary) -> bool:
	var keys: Array = region["keys"]
	var around := []
	for key in keys:
		var at := _grid_at(key, float(values[key]))
		if at.is_empty():
			return false
		around.append(at)
	return _all_allowed(region["allowed"], around, 0)


## Whether every setting below `node`, the indices of key `depth` on taken
## from `around[depth]` on, is allowed.
func _all_allowed(node, around: Array, depth: int) -> bool:
	for i in around[depth]:
		if depth == around.size() - 1:
			if str(node)[i] != "1":
				return false
		elif not _all_allowed(node[i], around, depth + 1):
			return false
	return true


## On a plant whose region records each grid furnace's settled coil
## (`coil_c`, M67.4): the furnace setting whose settled coil the coil stands at
## now — after a furnace step the coil takes some 1 500 s to follow, and the
## column runs at the coil's heat, not the setting's. Below the grid's coolest
## coil it is off the grid (no setting allowed); above its hottest, the top.
func _coil_furnace() -> float:
	var coils: Array = region["coil_c"]
	var grid: Array = region["grid"]["furnace"]
	var coil := _coil_k() - 273.15
	if coil < float(coils[0]):
		return float(grid[0]) - 1.0
	for i in coils.size() - 1:
		if coil <= float(coils[i + 1]):
			var share := (coil - float(coils[i])) / (float(coils[i + 1]) - float(coils[i]))
			return float(grid[i]) + share * (float(grid[i + 1]) - float(grid[i]))
	return float(grid[-1])


## For a press the region holds: each other key's nearest setting at which the
## press's target is allowed. Empty when no single other key frees it.
func _freeing(target: Dictionary, moved: String) -> String:
	var options: Array[String] = []
	for key in region["keys"]:
		if key == moved:
			continue
		var best := 0.0
		var best_distance := INF
		for value in region["grid"][key]:
			var trial := target.duplicate()
			trial[key] = float(value)
			var distance := absf(float(value) - float(target[key]))
			if distance < best_distance and _region_allows(trial):
				best = float(value)
				best_distance = distance
		if best_distance < INF:
			options.append("%s at %s" % [KEY_WORDS[key], _key_text(key, best)])
	return " or ".join(options)


## Freeing a held reboiler (M67.5): the column then runs free at the keys as
## they stand, which its region must allow — at the settings and at the coil's
## furnace. Held otherwise, naming the key setting that would free it. True
## when the press was held.
func _free_holds() -> bool:
	if region.is_empty() or not _held():
		return false
	var target := _key_values()
	var at_coil := target.duplicate()
	if region.has("coil_c"):
		at_coil["furnace"] = _coil_furnace()
	if _region_allows(target) and _region_allows(at_coil):
		return false
	var frees := _freeing(target, "")
	var text := "the reboiler stays held: freed at these settings the column is past its edge — %s (DESIGN %s)" % [
		(frees + " would free it") if frees != "" else "no single key frees it", PLANTS[plant_key]["range_ref"]
	]
	_say(text, true)
	if auto_run:
		print("column: t=%d  HELD: %s" % [sim.tick_index(), text])
	return true


## The region's refusal (M67.3, the user's decision 2, §72): a press whose
## target the column does not run at by every measured route is held, and the
## screen says which other key, at what setting, would free it. It never moves
## a key the player did not touch. True when the press was held.
func _region_holds(key: String, value: float) -> bool:
	var target := _key_values()
	target[key] = value
	# Where the coil still lags a furnace step, the press is judged at the
	# coil's furnace as well as the setting's (§72.9).
	var at_coil := {}
	if region.has("coil_c"):
		at_coil = target.duplicate()
		at_coil["furnace"] = _coil_furnace()
	if _region_allows(target) and (at_coil.is_empty() or _region_allows(at_coil)):
		return false
	var now := _key_text(key, _key_value(key))
	var text: String
	if _region_allows(target):
		text = "%s %s at %s: %s is past the column's edge while the coil stands at %s — it waits for the coil to follow the furnace" % [
			KEY_WORDS[key], _stays(key), now, _key_text(key, value), _c(_coil_k())
		]
	elif _grid_at(key, value).is_empty():
		text = "%s %s at %s: %s is outside its measured range" % [KEY_WORDS[key], _stays(key), now, _key_text(key, value)]
	else:
		var frees := _freeing(target, key)
		text = "%s %s at %s: %s is past the column's edge here — %s" % [
			KEY_WORDS[key], _stays(key), now, _key_text(key, value), (frees + " would free it") if frees != "" else "no other key frees it"
		]
	text += " (DESIGN %s)" % PLANTS[plant_key]["range_ref"]
	_say(text, true)
	if auto_run:
		print("column: t=%d  HELD: %s" % [sim.tick_index(), text])
	return true


## Send one command and put the engine's answer on screen.
func _send(what: String, command: Dictionary) -> void:
	var text := JSON.stringify(command)
	var err = JSON.parse_string(sim.apply_command(text))
	if err == null:
		# The settings as sent: a second press before the next tick reads them.
		snapshot = JSON.parse_string(sim.snapshot_json())
		# On a plant whose keys are not tested (§84.7), every key but
		# its product pumps says so with its result.
		if _untested() and command["cmd"] != "set_pump_on":
			what += " — NOT TESTED here: may be unrealistic, or stop the plant"
		_say(what, false)
		if auto_run:
			print("column: t=%d  %s  %s" % [sim.tick_index(), what, text])
	else:
		_say("%s: REFUSED — %s" % [what, err["message"]], true)
		if auto_run:
			print("column: t=%d  %s  REFUSED: %s" % [sim.tick_index(), what, err["message"]])


func _say(text: String, bad: bool) -> void:
	message = text
	message_bad = bad


## Whether this plant's keys other than its product pumps are untested: on,
## but outside any range measured on it (the user's decision, §84.7).
func _untested() -> bool:
	return PLANTS.get(plant_key, {}).get("untested", false)


# ---------------------------------------------------------------- reading

## Whether product `i`'s pump runs (M86.5).
func _pump_on(i: int) -> bool:
	return bool(_node(int(pump_ids[i]))["kind"].get("on", true))


func _node(id: int) -> Dictionary:
	return snapshot["nodes"][id]


func _edge(id: int) -> Dictionary:
	return snapshot["edges"][id]


func _column() -> Dictionary:
	return _node(column_id)


func _cascade() -> Dictionary:
	return _column()["kind"]["cascade"]


func _pumparounds() -> Array:
	return _cascade().get("pumparounds", [])


func _pumparound_scale() -> float:
	if design_pumparounds.is_empty():
		return 1.0
	return float(_pumparounds()[0]["duty"]) / float(design_pumparounds[0])


## The first pumparound's duty [MW]: the keys that step them in MW keep every
## one at the same duty.
func _pumparound_mw() -> float:
	if _pumparounds().is_empty():
		return 0.0
	return float(_pumparounds()[0]["duty"]) / 1.0e6


## The column's pumparound loops as SET (M72.2): each one's flow [kg/s] and
## return temperature [K], refreshed after every command sent. What a loop
## RAN at is `_loop_runs()`: short where its line cannot deliver, warmer
## where its cooler is at capacity — so the keys read these.
func _loop_settings() -> Array:
	return _cascade().get("loops", [])


## Each loop as it ran this tick (M72.1): flow, return temperature, duty,
## `at_capacity`, `short_kg_s`. Empty before the first tick.
func _loop_runs() -> Array:
	return _operation().get("loops", [])


func _has_loops() -> bool:
	return not design_loop_flows.is_empty()


## The loops' flow as a share of the file's — the keys keep them together, so
## the first loop's.
func _loops_flow_share() -> float:
	if not _has_loops():
		return 1.0
	return float(_loop_settings()[0]["flow"]) / float(design_loop_flows[0])


## The loops' return temperatures from the file's [K], the first loop's.
func _loops_return_k() -> float:
	if not _has_loops():
		return 0.0
	return float(_loop_settings()[0]["return_temperature"]) - float(design_loop_returns[0])


## Each tray's hydraulics as it ran, top tray first (M73.1, §78.3): its stage,
## pressure, share of flood, weep margin, pressure drop and downcomer backup.
## Empty on a column that declares no trays.
func _trays() -> Array:
	return _operation().get("trays", [])


func _has_trays() -> bool:
	return not _trays().is_empty()


## The stages whose trays flood (past jet flood, or the downcomer backed up
## past its limit) and weep, as the engine names them; absent while none does.
func _trays_flooding() -> Array:
	return _operation().get("trays_flooding", [])


func _trays_weeping() -> Array:
	return _operation().get("trays_weeping", [])


## The stages whose trays pass no liquid to the tray below (M74.4, §79.7):
## the liquid down the snapshot reads at zero — everything reaching the tray
## boils off or leaves as its draws. Shown, not refused (the user's decision).
## Empty on a column that publishes no liquid down.
func _trays_dry() -> Array:
	var down: Array = _operation().get("stage_liquid_mol_s", [])
	var dry := []
	for j in range(0, down.size() - 1):
		if float(down[j]) == 0.0:
			dry.append(j + 1)
	return dry


func _tray_most(field: String) -> float:
	var most := -INF
	for tray in _trays():
		most = maxf(most, float(tray[field]))
	return most


func _tray_least(field: String) -> float:
	var least := INF
	for tray in _trays():
		least = minf(least, float(tray[field]))
	return least


## The pressure the last tray runs at over the top's [Pa]: the drops fed
## back, each capped at jet flood (§78.9).
func _tray_span_pa() -> float:
	var trays := _trays()
	return float(trays[-1]["pressure_pa"]) - float(trays[0]["pressure_pa"])


## Stage numbers as runs, "1–3, 5"; "none" for none.
func _stage_ranges(stages: Array) -> String:
	if stages.is_empty():
		return "none"
	var parts: Array[String] = []
	var first := int(stages[0])
	var last := first
	for i in range(1, stages.size() + 1):
		if i < stages.size() and int(stages[i]) == last + 1:
			last = int(stages[i])
			continue
		parts.append(str(first) if first == last else "%d–%d" % [first, last])
		if i < stages.size():
			first = int(stages[i])
			last = first
	return ", ".join(parts)


## A loop by its two trays, "4→3".
func _loop_name(i: int) -> String:
	var settings: Dictionary = _loop_settings()[i]
	return "%d→%d" % [int(settings["draw_stage"]), int(settings["return_stage"])]


## Whether the column holds its reboiler (`reboiler_duty_mw`, M64): its
## reflux is then a result, and its declared `reflux_ratio` only a seed — but
## on a column that holds liquid (M74) the reflux stays as set, the drum's
## level setting the distillate. Such a column declared held commits its
## hold on its first tick, so before it the file's word is read.
func _held() -> bool:
	if _holds_liquid() and _cascade()["holdup"].get("state") == null:
		return bool(_cascade()["holdup"]["start_held"])
	return _cascade().has("reboiler_duty")


## Whether the column holds liquid on its trays, in a reflux drum and a base
## (M74, §79): a key moved then takes minutes to reach the products.
func _holds_liquid() -> bool:
	return _cascade().has("holdup")


## Whether the column's reflux is a result of its held reboiler rather than
## its setting: held, and holding no liquid.
func _reflux_is_result() -> bool:
	return _held() and not _holds_liquid()


## What the column that holds liquid read this tick (M74.3, §79.5): which
## stream holds the base, the drum's and base's levels and limits, and a level
## loop at its ceiling. Empty before the first tick.
func _holdup() -> Dictionary:
	return _operation().get("holdup", {})


## The column's condenser as a limit (M75), as its kind declares it — empty
## on a column without one.
func _condenser_declared() -> Dictionary:
	if not _holds_liquid():
		return {}
	var declared = _cascade()["holdup"].get("condenser")
	return declared if declared is Dictionary else {}


## The condenser as it ran this tick (M75.1): its pressure, capacity and
## flags — empty before the first tick and on a column without one.
func _condenser_ran() -> Dictionary:
	var ran = _holdup().get("condenser")
	return ran if ran is Dictionary else {}


## The relief valve as it ran this tick (M75.3): its opening, flow and
## temperature — empty where there is none, and on the settling first tick.
func _relief_ran() -> Dictionary:
	var ran = _operation().get("relief")
	return ran if ran is Dictionary else {}


## The pressure plant's loop named by `key` in its PLANTS entry, as it ran
## (M89.3) — empty on a plant without it.
func _loop(key: String) -> Dictionary:
	var name: String = PLANTS[plant_key].get(key, "")
	if name == "":
		return {}
	for control in snapshot.get("controls", []):
		if control["name"] == name:
			return control
	return {}


func _loop_manual(key: String) -> bool:
	return str(_loop(key).get("mode", "auto")) == "manual"


## The condenser's water inlet [°C] and its flow as a share of the file's.
func _water_c() -> float:
	return float(_condenser_declared().get("coolant", 273.15)) - 273.15


func _water_share() -> float:
	var flow = _condenser_declared().get("water_flow")
	return float(flow) / design_water if flow != null and design_water > 0.0 else 0.0


## The light gas's place in the slate, and its share of the crude [mass %].
func _light_gas_index() -> int:
	for c in snapshot["slate"].size():
		if snapshot["slate"][c]["name"] == "light_ends":
			return c
	return -1


func _light_gas_pct() -> float:
	if crude_id < 0:
		return 0.0
	return float(_node(crude_id)["kind"]["composition"]["mass_fractions"][_light_gas_index()]) * 100.0


## The charge loop's setpoint as a share of the file's.
func _feed_share() -> float:
	var charge := _loop("charge_loop")
	return float(charge["setpoint"]["kg_per_s"]) / design_charge if not charge.is_empty() and design_charge > 0.0 else 0.0


func _coolant_lost() -> bool:
	return bool(_condenser_declared().get("coolant_lost", false))


func _total_reflux() -> bool:
	return _holds_liquid() and bool(_cascade()["holdup"].get("total_reflux", false))


func _drain_shut() -> bool:
	return _holds_liquid() and bool(_cascade()["holdup"].get("slop_drain_shut", false))


## The liquid the column holds [kg]: its trays', its base's and its drum's.
## Zero before the first tick fills it.
func _held_kg() -> float:
	var state = _cascade()["holdup"].get("state")
	if state == null:
		return 0.0
	var total := float(state["drum_liquid"])
	for kg in state["stage_liquid"]:
		total += float(kg)
	return total


func _held_mw() -> float:
	return float(_cascade().get("reboiler_duty", 0.0)) / 1.0e6


## The hold the column declined this tick (M66.2): the duty asked for and the
## column's own reason, or empty while it runs at the duty it holds.
func _declined() -> Dictionary:
	return _column().get("column_reboiler_declined", {})


## The side draws the column cut back this tick (M67.1, docs/DESIGN.md §72.1):
## each draw's index to the share of its declared rate it ran at — its tray
## could not supply its share, so it took what leaves the tray its minimum
## liquid. Empty while every draw runs at its share.
func _cut_back() -> Dictionary:
	var shares := {}
	for cut in _column().get("column_draws_cut_back", []):
		shares[int(cut["draw"])] = float(cut["of_declared"])
	return shares


## A cut-back product's share in words: a percentage, or stopped once it rounds
## to nothing.
func _cut_words(share: float) -> String:
	return "STOPPED" if share < CUT_STOPPED else "at %.0f %%" % (share * 100.0)


## Whether the column runs above the reflux it is set to (never on a held one).
func _raised() -> bool:
	return not _reflux_is_result() and _reflux_ran() > _reflux_set() + 1e-9


func _steam_opening() -> float:
	return float(_node(steam_valve_id)["kind"]["opening"])


func _steam_kg_s() -> float:
	return float(_edge(steam_pipe_id)["stream"]["mass_flow"])


func _steam_k() -> float:
	return float(_edge(steam_pipe_id)["stream"]["temperature"])


func _operation() -> Dictionary:
	# Absent before the first tick and while the column is idle.
	return _column().get("column_operation", {})


func _duties() -> Dictionary:
	return _column().get("column_duty", {})


func _duty_w() -> float:
	return float(_node(furnace_id)["kind"]["duty"])


func _coil_k() -> float:
	return float(_node(furnace_id)["kind"]["coil"]["temperature"])


func _failure_k() -> float:
	return float(_node(furnace_id)["kind"]["tubes"]["failure_temperature"])


func _reflux_set() -> float:
	return float(_cascade()["reflux_ratio"])


func _reflux_ran() -> float:
	return float(_operation().get("reflux_ratio", _reflux_set()))


func _flash() -> float:
	return float(_operation().get("feed_vapour_fraction", 0.0))


func _feed_k() -> float:
	return float(_edge(feed_pipe_id)["stream"]["temperature"])


func _feed_kg_s() -> float:
	return float(_edge(feed_pipe_id)["stream"]["mass_flow"])


func _stage_temperatures() -> Array:
	return _operation().get("stage_temperatures_k", [])


func _stage_vapour() -> Array:
	return _operation().get("stage_vapour_mol_s", [])


## The stages (one-based) that send up no vapour this tick — a stage that
## stopped boiling (M74.5, §79.10): converged, under a thousandth of a
## mole a second where a boiling one sends hundreds.
func _stages_not_boiling() -> Array:
	var cold := []
	var vapour := _stage_vapour()
	for j in vapour.size():
		if float(vapour[j]) < 1.0e-3:
			cold.append(j + 1)
	return cold


func _c(kelvin: float) -> String:
	return "%.1f °C" % (kelvin - 273.15)


func _mw(field: String) -> float:
	return float(_duties().get(field, 0.0)) / 1.0e6


func _readout(tick: int) -> String:
	var pumparounds := "none"
	if PLANTS[plant_key].has("pumparound_mw"):
		pumparounds = "%.1f MW each" % _pumparound_mw()
	elif not design_pumparounds.is_empty():
		pumparounds = "%.0f%%" % (_pumparound_scale() * 100.0)
	var line := (
		"t=%5d  furnace=%6.2f MW  feed=%6.1f C  flash=%5.1f%%  reflux %s  condenser=%6.2f MW  reboiler=%6.2f MW  pumparounds=%s"
		% [
			tick,
			_duty_w() / 1.0e6,
			_feed_k() - 273.15,
			_flash() * 100.0,
			"ran=%.3f (a result)" % _reflux_ran() if _reflux_is_result() else "set=%.2f ran=%.3f" % [_reflux_set(), _reflux_ran()],
			_mw("condenser_w"),
			_mw("reboiler_w"),
			pumparounds,
		]
	)
	if steam_valve_id >= 0:
		var stages := _stage_temperatures()
		line += "  steam=%.0f%% %.3f kg/s  bottom=%.1f C" % [
			_steam_opening() * 100.0, _steam_kg_s(), float(stages[-1]) - 273.15 if not stages.is_empty() else 0.0
		]
	if not pump_ids.is_empty():
		var stopped: PackedStringArray = []
		for i in pump_ids.size():
			if not _pump_on(i):
				stopped.append(str(PLANTS[plant_key]["draws"][i][1]))
		line += "  pumps stopped: %s  products %s kg/s" % [
			", ".join(stopped) if not stopped.is_empty() else "none",
			" ".join(draw_ids.map(func(id): return "%.2f" % float(_edge(id)["stream"]["mass_flow"])))
		]
	if _holds_liquid() and not _holdup().is_empty():
		var h := _holdup()
		line += "  %s  drum %.0f%% %s  base %.0f%% %s%s  held %.1f t" % [
			"held: D on drum, B on base" if bool(h["reboiler_held"]) else "free: reboiler on base",
			float(h["drum_level"]) * 100.0, str(h["drum_limit"]), float(h["base_level"]) * 100.0, str(h["base_limit"]),
			_loop_max_words(h), _held_kg() / 1000.0
		]
		var ran := _condenser_ran()
		if not ran.is_empty():
			line += "  top=%.4f bar  capacity=%.2f MW%s  relief %.1f%% %.2f kg/s%s%s%s%s" % [
				float(ran["pressure_pa"]) / 1.0e5, float(ran["capacity_w"]) / 1.0e6, " COOLING LOST" if _coolant_lost() else "",
				float(_relief_ran().get("opening", 0.0)) * 100.0, float(_relief_ran().get("flow_kg_s", 0.0)),
				" AT CEILING" if bool(ran.get("at_ceiling", false)) else "", " total reflux" if _total_reflux() else "",
				" drain shut" if _drain_shut() else "", " backed up %.0f%%" % (float(ran.get("flooded_share", 0.0)) * 100.0) if float(ran.get("flooded_share", 0.0)) > 0.0 else ""
			]
			# The drum the loop holds and the drop above it (M90.2, §87.2).
			var line_ran = ran.get("overhead")
			if line_ran is Dictionary:
				line += "  drum=%.4f bar  drop=%.4f bar" % [float(line_ran["drum_pressure_pa"]) / 1.0e5, float(line_ran["drop_pa"]) / 1.0e5]
			var gas_ran = ran.get("make_up_gas")
			if gas_ran is Dictionary:
				line += "  N2=%.2f kg %.0f%% of tubes in %.3f out %.3f" % [
					float(gas_ran["held_kg"]), float(gas_ran["covered_share"]) * 100.0, float(gas_ran["supply_kg_s"]), float(gas_ran["vent_kg_s"])
				]
			var off = ran.get("off_gas")
			if off is Dictionary:
				line += "  vent %.0f%% %.2f kg/s off-gas, light gas %.1f%%" % [float(off["opening"]) * 100.0, float(off["oil_kg_s"]), _light_gas_pct()]
			if PLANTS[plant_key].has("pressure_loop"):
				var water = ran.get("water")
				line += "  tubes %.1f%% free%s  water %.0f C %.0f%% out %.1f C%s  feed %.2f kg/s  outlet %.2f C%s  coil %.1f C" % [
					float(_loop("pressure_loop")["output"]) * 100.0, " MANUAL" if _loop_manual("pressure_loop") else "",
					_water_c(), _water_share() * 100.0, float(water["outlet_k"]) - 273.15 if water is Dictionary else 0.0,
					" BOILING" if water is Dictionary and bool(water.get("boiling", false)) else "",
					float(_edge(charge_pipe_id)["stream"]["mass_flow"]), float(_node(furnace_id)["temperature_k"]) - 273.15,
					" furnace MANUAL" if _loop_manual("outlet_loop") else "", _coil_k() - 273.15
				]
	elif PLANTS[plant_key].has("reboiler"):
		if not _held():
			line += "  reboiler free"
		elif _declined().is_empty():
			line += "  reboiler held"
		else:
			line += "  reboiler DECLINED %.2f MW" % (float(_declined()["asked_w"]) / 1.0e6)
	if _has_loops():
		var duties: Array[String] = []
		for run in _loop_runs():
			duties.append("%.1f%s" % [float(run["duty_w"]) / 1.0e6, _loop_flag(run)])
		line += "  loops=%.0f%% return %+.0f K, %s MW" % [_loops_flow_share() * 100.0, _loops_return_k(), "/".join(duties)]
	if _has_trays():
		line += "  trays %.0f-%.0f%% of flood, +%.1f mbar, flooding [%s] weeping [%s]" % [
			_tray_least("flood_fraction") * 100.0, _tray_most("flood_fraction") * 100.0, _tray_span_pa() / 100.0,
			_stage_ranges(_trays_flooding()), _stage_ranges(_trays_weeping())
		]
		if not _trays_dry().is_empty():
			line += " dry [%s]" % _stage_ranges(_trays_dry())
	var cut := _cut_back()
	if not cut.is_empty():
		var named: Array[String] = []
		for i in cut:
			named.append("%s %s" % [PLANTS[plant_key]["draws"][i][1], _cut_words(cut[i])])
		line += "  cut back: %s" % ", ".join(named)
	return line


# ---------------------------------------------------------------- drawing

const FURNACE_RECT := Rect2(40, 330, 150, 170)
## The level chart (M83), where a plant with one draws it in place of the
## furnace: a sample every this many seconds of plant time, twenty minutes of
## them, the levels on a fixed 0–100 % scale.
const LEVEL_RECT := Rect2(70, 352, 175, 128)
const LEVEL_SAMPLE_S := 5.0
const LEVEL_SAMPLES := 240
const LEVEL_AXIS := {"step": 25.0, "range": [0.0, 100.0]}
const DRUM_LINE := Color(0.40, 0.70, 0.95)
const BASE_LINE := Screen.WARN
const COLUMN_RECT := Rect2(330, 130, 100, 380)
const PRODUCT_X := 520.0
const BAR_WIDTH := 140.0
const PANEL_X := 800.0
## A cut-back draw under this share of its declared rate reads as stopped: its
## percentage would round to nothing (M67.1's floor is a millionth).
const CUT_STOPPED := 0.005

const BACKGROUND := Screen.BACKGROUND
const SHELL := Screen.SHELL
const PIPE := Screen.PIPE
const COOL := Screen.COOL
const HOT := Screen.HOT
const FLAME := Screen.FLAME
const VAPOUR := Color(0.85, 0.85, 0.95, 0.55)
const COOLER := Color(0.40, 0.75, 0.95)
const INK := Screen.INK
const DIM := Screen.DIM
const GOOD := Screen.GOOD
const BAD := Screen.BAD
const WARN := Screen.WARN
## One colour per cut of the slate, lightest first.
const CUT_COLORS := [
	Color(0.95, 0.90, 0.45),
	Color(0.95, 0.70, 0.30),
	Color(0.55, 0.85, 0.55),
	Color(0.40, 0.70, 0.95),
	Color(0.65, 0.50, 0.90),
	Color(0.55, 0.40, 0.35),
	# Water, the seventh member on a wet plant's slate (M62).
	Color(0.30, 0.85, 0.85),
]
const STEAM := Color(0.92, 0.92, 0.98)
## The stage colour scale [K]: cool at the top of a crude column, hot at its foot.
const STAGE_COLD_K := 373.15
const STAGE_HOT_K := 873.15


func _draw() -> void:
	draw_rect(Rect2(Vector2.ZERO, get_viewport_rect().size), BACKGROUND)
	if halted != "" and snapshot.is_empty():
		_text(Vector2(30, 40), "HALTED — %s" % halted, BAD)
		return
	if snapshot.is_empty():
		return

	Screen.alarms(self, snapshot)
	_text(Vector2(30, 34), PLANTS[plant_key]["title"], INK, 20)
	_text(
		Vector2(30, 60),
		"t = %.0f s    %d tick(s) per frame%s" % [float(snapshot.get("sim_time", 0.0)), ticks_per_frame, "    PAUSED" if paused else ""],
		DIM
	)

	_draw_furnace()
	_draw_overhead()
	_draw_column()
	_draw_trays()
	_draw_products()
	_draw_panel()

	# Short of the panel, whose last lines (the key limits) reach this low.
	draw_multiline_string(
		ThemeDB.fallback_font, Vector2(30, 571), message, HORIZONTAL_ALIGNMENT_LEFT,
		PANEL_X - 30.0 - 24.0, 12, 3, BAD if message_bad else GOOD
	)
	var keys := "Up/Down furnace   W/S reflux   E/D pumparounds   Space pause   [ ] speed"
	if PLANTS[plant_key].has("pressure_loop"):
		keys = "Up/Down furnace  O/L U/J water  A/Z feed  M H loops  W/S reflux  E/D R/F loops  T/G Y reboiler  C X V  Space [ ]"
		if crude_id >= 0:
			keys = keys.replace("A/Z feed", "A/Z feed  N/B light gas  , . vent target")
	elif PLANTS[plant_key].has("overhead"):
		keys = "Up/Down furnace   W/S reflux   E/D loops' flow   R/F loops' return   T/G reboiler   Y free it   C cooling   X total reflux   V drain   Space pause   [ ] speed"
	elif not pump_ids.is_empty():
		keys = "F1–F5 pumps   Up/Down furnace   W/S reflux   E/D R/F loops   T/G Y reboiler   (all but F1–F5 untested here)   Space pause   [ ] speed"
	elif _holds_liquid():
		keys = "Up/Down furnace   W/S reflux   E/D loops' flow   R/F loops' return   T/G reboiler   Y free it   Space pause   [ ] speed"
	elif PLANTS[plant_key].has("reboiler"):
		keys = "Up/Down furnace   R/F steam   E/D pumparounds   T/G reboiler   Y free it   Space pause   [ ] speed"
	elif steam_valve_id >= 0:
		keys = "Up/Down furnace   R/F steam   E/D pumparounds   Space pause   [ ] speed"
	elif _has_loops():
		keys = "Up/Down furnace   W/S reflux   E/D loops' flow   R/F loops' return   Space pause   [ ] speed"
	# Both legends stop short of the panel, whose last lines reach this low.
	Screen.legend(self, Vector2(30, 621), [
		keys,
		"start over:  1 crude  2 hot feed  3 overheated  4 steam  5 cold  6 loops  7 trays  8 holdup  9 overfill  0 pumps  - lifted  = pressure  \\ drum  K reactor",
	], DIM, 16, 20.0, PANEL_X - 30.0 - 24.0)
	if halted != "":
		var stop := "HALTED — %s" % halted
		if _untested():
			stop += "   (this plant's keys are not tested: %s starts it over)" % {"pumps_grade": "0", "pumps_lifted": "-"}.get(plant_key, "K")
		draw_multiline_string(
			ThemeDB.fallback_font, Vector2(30, 90), stop, HORIZONTAL_ALIGNMENT_LEFT,
			get_viewport_rect().size.x - 60, 15, 3, BAD
		)


## The column's overhead where its condenser is a limit (M75, §80), drawn in
## the clear space right of the column's top, between the naphtha and the
## kerosene: a relief valve (the bow-tie) on the column's top, named, with the
## pressure it opens at and how far open it is; its line, red while it vents,
## runs right and down into the FOOT of a flare stack, an arrow on it toward
## the flare; the gas burns at the stack's tip, the flame sized by what it
## vents (a pilot while nothing does). Beside the stack, in words, what the
## flare burns and how much, and a bar of what that gas is, in the products'
## cut colours. Every number is the snapshot's; nothing drawn on a column
## without a condenser limit.
func _draw_overhead() -> void:
	var declared := _condenser_declared()
	var ran := _condenser_ran()
	if declared.is_empty() or ran.is_empty():
		return
	var relief := _relief_ran()
	var venting := float(relief.get("flow_kg_s", 0.0))
	var open := float(relief.get("opening", 0.0))
	var line_color := BAD if venting > 0.0 else PIPE
	# The valve on the column's top right, its outlet up to the header.
	var nozzle := COLUMN_RECT.position + Vector2(COLUMN_RECT.size.x - 12, 0)
	var valve := nozzle + Vector2(0, -9)
	var header_y := nozzle.y - 22
	var drop_x := 565.0
	var stack_foot := Vector2(600, 190)
	var stack_tip := Vector2(600, 145)
	draw_line(nozzle, valve, PIPE, 3.0)
	draw_polyline(
		PackedVector2Array([valve + Vector2(0, -7), Vector2(nozzle.x, header_y), Vector2(drop_x, header_y), Vector2(drop_x, stack_foot.y), stack_foot]),
		line_color, 3.0
	)
	# The valve: two triangles tip to tip across the flow (a bow-tie).
	var body := BAD if open > 0.0 else SHELL
	draw_colored_polygon(PackedVector2Array([valve + Vector2(-7, 7), valve + Vector2(7, 7), valve]), body)
	draw_colored_polygon(PackedVector2Array([valve + Vector2(-7, -7), valve + Vector2(7, -7), valve]), body)
	# Its words under the header, clear of the naphtha's pipe above it.
	_text(Vector2(nozzle.x + 16, header_y + 18), "relief valve", INK, 12)
	var set_bar := float(declared.get("relief", {}).get("set_pressure", 0.0)) / 1.0e5
	_text(Vector2(nozzle.x + 16, header_y + 32), "opens at %.2f bar" % set_bar, DIM, 12)
	_text(
		Vector2(nozzle.x + 16, header_y + 46),
		"%.0f %% open" % (open * 100.0) if open > 0.0 else "shut",
		BAD if open > 0.0 else DIM, 12
	)
	# The flow's way: an arrowhead on the last run, into the stack's foot.
	var arrow := Vector2(stack_foot.x - 14, stack_foot.y)
	draw_colored_polygon(PackedVector2Array([arrow + Vector2(-8, -6), arrow + Vector2(-8, 6), arrow + Vector2(2, 0)]), line_color)
	# The stack, the gas rising inside it to burn at the tip.
	draw_line(stack_foot + Vector2(0, 2), stack_tip, SHELL, 6.0)
	# The drum's off-gas burns here too, by a line of its own (M95.1, §94).
	var off = _condenser_ran().get("off_gas")
	var vented := float(off["vent_kg_s"]) if off is Dictionary else 0.0
	var burning := venting + vented
	var height := 6.0
	if burning > 0.0:
		height = 12.0 + 30.0 * clampf(burning / 80.0, 0.0, 1.0)
	_draw_flame(stack_tip, height)
	# What it does, in words, and what it is burning.
	var words := Vector2(stack_tip.x + 18, stack_tip.y - 12)
	_text(words, "FLARE", INK, 13)
	_text(words + Vector2(0, 15), "burns the vapour the", DIM, 12)
	_text(words + Vector2(0, 29), "condenser can't take", DIM, 12)
	if burning > 0.0:
		_text(words + Vector2(0, 45), "%.1f kg/s burning" % burning, FLAME, 13)
		var fractions: Array = relief.get("composition", {}).get("mass_fractions", [])
		if vented > 0.0:
			_text(words + Vector2(0, 76), "the drum's off-gas" if venting <= 0.0 else "%.1f of it off-gas" % vented, DIM, 12)
			if venting <= 0.0:
				fractions = _edge(vent_pipe_id)["stream"]["composition"]["mass_fractions"]
		var bar := Rect2(words + Vector2(0, 52), Vector2(120, 8))
		var x := bar.position.x
		for c in fractions.size():
			var width := bar.size.x * float(fractions[c])
			draw_rect(Rect2(Vector2(x, bar.position.y), Vector2(width, bar.size.y)), CUT_COLORS[c % CUT_COLORS.size()])
			x += width
		draw_rect(bar, SHELL, false, 1.0)
	else:
		_text(words + Vector2(0, 45), "idle: valve shut", DIM, 13)


## A flame standing on `base`, `height` px tall: a round-bottomed tongue with
## a yellow core — not a triangle, which would read as an arrow.
func _draw_flame(base: Vector2, height: float) -> void:
	for layer in [[1.0, FLAME], [0.55, Color(1.0, 0.85, 0.35)]]:
		var h: float = height * float(layer[0])
		var radius := maxf(h * 0.26, 2.0)
		var centre := base - Vector2(0, radius)
		var points := PackedVector2Array()
		# The lower half-circle, left to right, then up to the tip.
		for i in 9:
			var angle := PI - PI * float(i) / 8.0
			points.append(centre + Vector2(cos(angle), sin(angle)) * radius)
		points.append(base - Vector2(0, h))
		draw_colored_polygon(points, layer[1])


## The overhead's lines on the panel (M75, §80), in place of the furnace's
## (the furnace's numbers stand beside it on the left): the pressure against
## the set and its alarm, what the condenser can take, the relief, and the
## operator's three handles. Returns the next line's y.
func _draw_overhead_panel(y: float) -> float:
	var ran := _condenser_ran()
	_text(Vector2(PANEL_X, y), "OVERHEAD", DIM)
	y += 24
	if ran.is_empty():
		return y
	var relief := _relief_ran()
	var venting := float(relief.get("flow_kg_s", 0.0))
	var state := ""
	var color := INK
	if bool(ran.get("at_ceiling", false)):
		state = "  HELD: ALARM"
		color = BAD
	elif bool(ran.get("at_design", false)):
		state = "  RELIEF LIFTING"
		color = BAD
	elif bool(ran.get("at_capacity", false)):
		state = "  PRESSURE HIGH"
		color = WARN
	# The overhead's drop (M90.2, §87.2): the loop holds the drum, and the
	# top stands above it; the set is the drum's.
	var line = ran.get("overhead")
	var held_pa := float(line["drum_pressure_pa"]) if line is Dictionary else float(ran["pressure_pa"])
	if state == "" and held_pa < 101325.0 and PLANTS[plant_key].has("pressure_loop"):
		# Only the pressure loop in MANUAL on cold water reaches a vacuum; a
		# sharp return from one can stop the pressure plant (measured, §86.3;
		# C38). The drum plant's returns all ran (§87.4), still untested as a
		# real column under a vacuum it was not built for.
		state = "  VACUUM: UNTESTED"
		color = WARN
	# Make-up gas in the overhead (M94, §92): it holds the pressure up while
	# its valve feeds it, and what stays afterwards still covers tubes.
	var gas = ran.get("make_up_gas")
	if gas is Dictionary and float(gas["held_kg"]) > 0.0 and state in ["", "  VACUUM: UNTESTED"]:
		state = "  NITROGEN IN"
		color = WARN
	# Its vent carrying the drum's vapour (M95.1, §94): the condenser has all
	# its tubes and the vent has the pressure.
	var off = ran.get("off_gas")
	var off_kg_s := float(off["oil_kg_s"]) if off is Dictionary else 0.0
	if off_kg_s > 0.0 and state in ["", "  PRESSURE HIGH", "  NITROGEN IN"]:
		state = "  VENTING"
		color = WARN
	if line is Dictionary:
		_text(Vector2(PANEL_X, y), "drum %.2f bar (set %.2f)%s" % [held_pa / 1.0e5, float(ran["set_pressure_pa"]) / 1.0e5, state], color)
		y += 20
		_text(Vector2(PANEL_X, y), "top %.2f bar: %.2f above the drum, its line's friction" % [float(ran["pressure_pa"]) / 1.0e5, float(line["drop_pa"]) / 1.0e5], INK, 14)
		y += 18
		if tick_ms > 50.0:
			# While the pressure moves fast (the water lost, or back) the
			# pressure search takes ~10 tries a tick here after M90.3's
			# faster search (§87.3; ~22 before), each ~2–3 steps as the drum
			# settles, and runs twice a tick (C42): the screen can still slow.
			_text(Vector2(PANEL_X, y), "SLOW: %.0f ms a tick while the pressure moves fast (C42)" % tick_ms, WARN, 14)
			y += 18
	else:
		_text(Vector2(PANEL_X, y), "top %.2f bar (normal %.2f)%s" % [float(ran["pressure_pa"]) / 1.0e5, float(ran["set_pressure_pa"]) / 1.0e5, state], color)
		y += 20
	var lost := _coolant_lost()
	if PLANTS[plant_key].has("pressure_loop"):
		y = _draw_loops_panel(y, ran)
	else:
		_text(Vector2(PANEL_X, y), "condenser can take %.1f MW%s" % [float(ran["capacity_w"]) / 1.0e6, ": COOLING LOST" if lost else ""], BAD if lost else INK, 14)
		y += 18
	var out := "relief %.0f %% open, %.1f kg/s to the flare" % [float(relief.get("opening", 0.0)) * 100.0, venting]
	if off is Dictionary:
		out = "relief %.0f %% open, %.1f kg/s   off-gas vent %.0f %%, %.1f kg/s" % [
			float(relief.get("opening", 0.0)) * 100.0, venting, float(off["opening"]) * 100.0, off_kg_s
		]
		var vent := _loop("vent_loop")
		if not vent.is_empty():
			out = "relief %.0f %%, %.1f kg/s   vent %.0f %%, %.1f kg/s, holds %s" % [
				float(relief.get("opening", 0.0)) * 100.0, venting, float(off["opening"]) * 100.0, off_kg_s,
				"nothing: MANUAL" if _loop_manual("vent_loop") else "%.2f bar" % (float(vent["setpoint"]["pa"]) / 1.0e5)
			]
	_text(Vector2(PANEL_X, y), out, BAD if venting > 0.0 else (WARN if off_kg_s > 0.0 else INK), 14)
	y += 18
	var flooded := float(ran.get("flooded_share", 0.0))
	# What nitrogen is in it takes the drain's line, unless that has news.
	if gas is Dictionary and float(gas["held_kg"]) > 0.0 and not (_drain_shut() or _total_reflux() or flooded > 0.0):
		var way := "both its valves shut"
		if float(gas["supply_kg_s"]) > 0.0:
			way = "%.3f kg/s in" % float(gas["supply_kg_s"])
		elif float(gas["vent_kg_s"]) > 0.0:
			way = "%.3f kg/s out" % float(gas["vent_kg_s"])
		_text(Vector2(PANEL_X, y), "nitrogen %.1f kg on %.0f %% of the tubes, %s" % [float(gas["held_kg"]), float(gas["covered_share"]) * 100.0, way], WARN, 14)
		return y
	_text(
		Vector2(PANEL_X, y),
		"drain %s   total reflux %s%s" % ["SHUT" if _drain_shut() else "open", "ON" if _total_reflux() else "off", "   condenser %.0f %% backed up" % (flooded * 100.0) if flooded > 0.0 else ""],
		WARN if _drain_shut() or _total_reflux() or flooded > 0.0 else INK,
		14
	)
	return y


## The pressure plant's lines (M89.3, §86.3), in place of the condenser's
## one: what it can take and the share of its tubes its loop frees, and its
## water. Returns the next line's y.
func _draw_loops_panel(y: float, ran: Dictionary) -> float:
	var pressure := _loop("pressure_loop")
	var share := float(pressure.get("output", 1.0))
	var words := "condenser can take %.1f MW, tubes %.0f %% free" % [float(ran["capacity_w"]) / 1.0e6, share * 100.0]
	var color := INK
	if _coolant_lost():
		words += ": COOLING LOST"
		color = BAD
	elif _loop_manual("pressure_loop"):
		words += " (MANUAL)"
		color = WARN
	elif share >= 0.9999:
		words += ": ALL FREE"
		color = WARN
	elif share <= 0.0001:
		words += ": ALL FLOODED"
		color = WARN
	_text(Vector2(PANEL_X, y), words, color, 14)
	y += 18
	var water = ran.get("water")
	if water is Dictionary:
		var boiling := bool(water.get("boiling", false))
		var flow := _water_share()
		_text(
			Vector2(PANEL_X, y),
			"cooling water %.0f °C in, %.0f %% of its flow, out %.1f °C%s" % [_water_c(), flow * 100.0, float(water["outlet_k"]) - 273.15, ": BOILING" if boiling else ""],
			BAD if boiling or flow <= 0.0 else (WARN if not is_equal_approx(flow, 1.0) or not is_equal_approx(_water_c(), 35.0) else INK),
			14
		)
		y += 18
	return y


## The furnace: flames sized by its duty, the coil coloured toward its tube limit.
func _draw_furnace() -> void:
	if PLANTS[plant_key].get("level_chart", false):
		_draw_level_chart()
		return
	draw_rect(FURNACE_RECT, Color(0.13, 0.12, 0.12))
	draw_rect(FURNACE_RECT, SHELL, false, 3.0)
	var mw := _duty_w() / 1.0e6
	if mw > 0.0:
		var height := minf(FURNACE_RECT.size.y - 30, 15.0 + sqrt(mw) * 14.0)
		var base := FURNACE_RECT.position + Vector2(20, FURNACE_RECT.size.y)
		var step := (FURNACE_RECT.size.x - 40) / 4.0
		for i in 4:
			var x := base.x + step * (i + 0.5)
			draw_colored_polygon(
				PackedVector2Array([Vector2(x - step * 0.4, base.y), Vector2(x, base.y - height), Vector2(x + step * 0.4, base.y)]),
				FLAME
			)
	var coil := _coil_k()
	var coil_color := COOL.lerp(HOT, clampf((coil - 293.15) / (_failure_k() - 293.15), 0.0, 1.0))
	for row in 4:
		var y := FURNACE_RECT.position.y + 25 + row * 16.0
		draw_line(Vector2(FURNACE_RECT.position.x + 20, y), Vector2(FURNACE_RECT.end.x - 20, y), coil_color, 4.0)
	_text(FURNACE_RECT.position + Vector2(0, -26), "furnace  %.1f MW" % mw, FLAME if mw > 0.0 else DIM)
	_text(FURNACE_RECT.position + Vector2(0, -8), "coil %s (tubes fail %s)" % [_c(coil), _c(_failure_k())], DIM, 13)

	# The transfer line, into the feed stage.
	var feed_y := _stage_y(int(_cascade()["feed_stage"]) - 1)
	var out := Vector2(FURNACE_RECT.end.x, FURNACE_RECT.position.y + 40)
	draw_polyline(PackedVector2Array([out, Vector2(260, out.y), Vector2(260, feed_y), Vector2(COLUMN_RECT.position.x, feed_y)]), PIPE, 6.0)
	_text(FURNACE_RECT.position + Vector2(0, FURNACE_RECT.size.y + 20), "feed %s, %.0f kg/s" % [_c(_feed_k()), _feed_kg_s()], INK, 14)
	var flashes := "%.0f %% flashes in the column" % (_flash() * 100.0)
	if crude_id >= 0:
		flashes = "%.0f %% flashes   light gas %.1f %%" % [_flash() * 100.0, _light_gas_pct()]
	_text(FURNACE_RECT.position + Vector2(0, FURNACE_RECT.size.y + 38), flashes, WARN if _flash() > 0.0 else DIM, 13)
	_draw_feed_loops()


## The pressure plant's furnace and feed loops (M89.3), in words beside the
## furnace they work: the outlet loop above its name, the charge loop under
## the feed's lines. Nothing on a plant without them.
func _draw_feed_loops() -> void:
	var outlet := _loop("outlet_loop")
	if not outlet.is_empty():
		var manual := _loop_manual("outlet_loop")
		# Short: the column's pipes start a few px past it. The outlet itself
		# is the feed's temperature, under the furnace.
		_text(
			FURNACE_RECT.position + Vector2(0, -44),
			"its loop MANUAL: firing held" if manual else "its loop AUTO: outlet set %.0f °C" % (float(outlet["setpoint"]["k"]) - 273.15),
			WARN if manual else DIM,
			13
		)
	var charge := _loop("charge_loop")
	if not charge.is_empty():
		_text(
			FURNACE_RECT.position + Vector2(0, FURNACE_RECT.size.y + 56),
			"feed loop set %.1f kg/s (%.0f %%)" % [float(charge["setpoint"]["kg_per_s"]), _feed_share() * 100.0],
			DIM if is_equal_approx(_feed_share(), 1.0) else WARN,
			13
		)


## On a plant with a level chart (M83): the furnace in words, the drum's and
## base's levels over the last twenty minutes where its picture would be, the
## transfer line from the furnace's words into the feed stage, and the feed's
## lines under the chart as under the furnace.
func _draw_level_chart() -> void:
	var mw := _duty_w() / 1.0e6
	_text(FURNACE_RECT.position + Vector2(0, -26), "furnace  %.1f MW" % mw, FLAME if mw > 0.0 else DIM)
	_text(FURNACE_RECT.position + Vector2(0, -8), "coil %s (tubes fail %s)" % [_c(_coil_k()), _c(_failure_k())], DIM, 13)
	var feed_y := _stage_y(int(_cascade()["feed_stage"]) - 1)
	var out := Vector2(190, FURNACE_RECT.position.y - 32)
	draw_polyline(PackedVector2Array([out, Vector2(260, out.y), Vector2(260, feed_y), Vector2(COLUMN_RECT.position.x, feed_y)]), PIPE, 6.0)
	var series := []
	var drum := []
	var base := []
	for sample in level_samples:
		drum.append([sample[0], sample[1]])
		base.append([sample[0], sample[2]])
	series.append([drum, DRUM_LINE, 2.0])
	series.append([base, BASE_LINE, 2.0])
	Screen.chart(
		self, LEVEL_RECT, "levels, % full", series, [], LEVEL_AXIS,
		levels_taken - 1, float(LEVEL_SAMPLES - 1), ["-20 min", "now"]
	)
	_text(Vector2(LEVEL_RECT.position.x + 52, LEVEL_RECT.end.y + 16), "drum", DRUM_LINE, 12)
	_text(Vector2(LEVEL_RECT.position.x + 92, LEVEL_RECT.end.y + 16), "base", BASE_LINE, 12)
	_text(FURNACE_RECT.position + Vector2(0, FURNACE_RECT.size.y + 20), "feed %s, %.0f kg/s" % [_c(_feed_k()), _feed_kg_s()], INK, 14)
	_text(FURNACE_RECT.position + Vector2(0, FURNACE_RECT.size.y + 38), "%.0f %% flashes in the column" % (_flash() * 100.0), WARN if _flash() > 0.0 else DIM, 13)


func _stage_count() -> int:
	return int(_cascade()["stages"])


## The centre of stage `j` (zero-based from the top) on the column.
func _stage_y(j: int) -> float:
	var pitch := COLUMN_RECT.size.y / _stage_count()
	return COLUMN_RECT.position.y + (j + 0.5) * pitch


## The column: one band per stage coloured by its temperature, the vapour each
## stage sends up as a bar beside it, the condenser and reflux above, the
## reboiler below, and each pumparound as a cooler on its stage.
func _draw_column() -> void:
	var temperatures := _stage_temperatures()
	var vapour := _stage_vapour()
	var stages := _stage_count()
	var pitch := COLUMN_RECT.size.y / stages
	var feed_molar := 1.0
	for v in vapour:
		feed_molar = maxf(feed_molar, float(v))
	for j in stages:
		var band := Rect2(COLUMN_RECT.position + Vector2(0, j * pitch), Vector2(COLUMN_RECT.size.x, pitch))
		var color := Color(0.18, 0.19, 0.22)
		if j < temperatures.size():
			color = COOL.lerp(HOT, clampf((float(temperatures[j]) - STAGE_COLD_K) / (STAGE_HOT_K - STAGE_COLD_K), 0.0, 1.0))
		draw_rect(band, color)
		if j < temperatures.size():
			draw_rect(Rect2(band.position + Vector2(18, pitch * 0.5 - 9), Vector2(64, 16)), Color(0.05, 0.05, 0.07, 0.6))
			_text(band.position + Vector2(22, pitch * 0.5 + 4), _c(float(temperatures[j])), INK, 12)
		draw_line(band.position, band.position + Vector2(band.size.x, 0), SHELL, 1.0)
		# A tray that floods or weeps (M73): outlined, and lettered beside its
		# temperature; flooding wins where a tray does both.
		var trouble := _tray_trouble(j + 1)
		if trouble != "":
			var mark := BAD if trouble.begins_with("F") else WARN
			draw_rect(band.grow(-1.5), mark, false, 3.0)
			draw_rect(Rect2(band.position + Vector2(84, pitch * 0.5 - 9), Vector2(13, 16)), Color(0.05, 0.05, 0.07, 0.85))
			_text(band.position + Vector2(86, pitch * 0.5 + 4), trouble.left(1), mark, 13)
		if j < vapour.size():
			var width := 40.0 * float(vapour[j]) / feed_molar
			draw_rect(Rect2(Vector2(COLUMN_RECT.position.x - 6 - width, band.position.y + pitch * 0.3), Vector2(width, pitch * 0.4)), VAPOUR)
	draw_rect(COLUMN_RECT, SHELL, false, 3.0)
	_text(COLUMN_RECT.position + Vector2(-64, COLUMN_RECT.size.y + 14), "vapour up", DIM, 12)

	# Condenser and reflux.
	var top := COLUMN_RECT.position + Vector2(COLUMN_RECT.size.x * 0.5, 0)
	var condenser := _condenser_point()
	draw_line(top, condenser, PIPE, 4.0)
	draw_circle(condenser, 14, COOLER)
	var raised := _raised()
	_text(condenser + Vector2(-250, -4), "condenser %.1f MW" % _mw("condenser_w"), INK, 14)
	var reflux_label := "reflux %.2f%s" % [_reflux_ran(), "  RAISED (set %.1f)" % _reflux_set() if raised else ""]
	if _reflux_is_result():
		reflux_label = "reflux %.2f, a result" % _reflux_ran()
	_text(condenser + Vector2(-250, 14), reflux_label, WARN if raised else DIM, 14)
	# A column that holds liquid (M74): its reflux drum beside the condenser
	# and its base beside the reboiler, each filled to its level.
	var holdup := _holdup()
	if not holdup.is_empty():
		var drum := _drum_rect()
		draw_line(condenser + Vector2(14, 0), Vector2(drum.position.x, drum.get_center().y), PIPE, 3.0)
		_draw_level(drum, float(holdup["drum_level"]), str(holdup["drum_limit"]), bool(holdup["drum_loop_at_max"]))
		_text(drum.position + Vector2(0, -5), "drum %.0f %%" % (float(holdup["drum_level"]) * 100.0), _limit_color(str(holdup["drum_limit"])), 12)

	var foot := COLUMN_RECT.position + Vector2(COLUMN_RECT.size.x * 0.5, COLUMN_RECT.size.y)
	if steam_pipe_id >= 0:
		# The stripping steam, into the bottom stage from the left.
		var bottom_y := _stage_y(_stage_count() - 1)
		var from := Vector2(FURNACE_RECT.end.x + 6, bottom_y)
		draw_line(from, Vector2(COLUMN_RECT.position.x, bottom_y), STEAM, 3.0)
		_text(from + Vector2(0, -22), "steam %.2f kg/s" % _steam_kg_s(), STEAM, 13)
		_text(from + Vector2(0, -7), "%s, valve %.0f %%" % [_c(_steam_k()), _steam_opening() * 100.0], DIM, 11)
	# The reboiler, where the column has one (`_reboiler_rect`).
	var reboiler := _reboiler_rect()
	if reboiler.has_area():
		draw_line(foot, reboiler.position + Vector2(30, 0), PIPE, 4.0)
		draw_rect(reboiler, Color(0.35, 0.18, 0.10))
		draw_rect(reboiler, SHELL, false, 2.0)
		# Close under the reboiler, clear of the message's row below it.
		_text(reboiler.position + Vector2(-60, 40), "reboiler %.1f MW%s" % [_mw("reboiler_w"), "  held" if _held() else ""], INK, 14)
	if not holdup.is_empty():
		var base := Rect2(foot + Vector2(-50, 10), Vector2(14, 26))
		_draw_level(base, float(holdup["base_level"]), str(holdup["base_limit"]), bool(holdup["base_loop_at_max"]))
		_text(base.position + Vector2(-82, 18), "base %.0f %%" % (float(holdup["base_level"]) * 100.0), _limit_color(str(holdup["base_limit"])), 12)

	# Pumparounds, left of the column at their stages.
	for pumparound in _pumparounds():
		var y := _stage_y(int(pumparound["stage"]) - 1)
		var at := Vector2(COLUMN_RECT.end.x + 2, y)
		draw_line(at, at + Vector2(10, 0), COOLER, 3.0)
		draw_circle(at + Vector2(16, 0), 6, COOLER)
		_text(at + Vector2(26, 16), "%.1f MW off" % (float(pumparound["duty"]) / 1.0e6), COOLER, 11)

	# Pumparound loops (M72): a line out of the draw tray, through its
	# cooler, back into the tray above; its flow, return and duty beside it,
	# in warning where the cooler is at its limit or the line falls short.
	var runs := _loop_runs()
	for i in runs.size():
		var run: Dictionary = runs[i]
		var draw_y := _stage_y(int(run["draw_stage"]) - 1)
		var return_y := _stage_y(int(run["return_stage"]) - 1)
		var x := COLUMN_RECT.end.x + 16
		var running := float(run["flow_kg_s"]) > 0.0
		var color := COOLER if running else DIM
		draw_polyline(
			PackedVector2Array([Vector2(COLUMN_RECT.end.x, draw_y), Vector2(x, draw_y), Vector2(x, return_y), Vector2(COLUMN_RECT.end.x, return_y)]),
			color, 3.0
		)
		draw_circle(Vector2(x, (draw_y + return_y) * 0.5), 6, color)
		var flagged := _loop_flag(run) != ""
		_text(Vector2(x + 10, return_y + 4), "%.0f kg/s → %s" % [float(run["flow_kg_s"]), _c(float(run["return_temperature_k"]))], WARN if flagged else color, 10)
		_text(Vector2(x + 10, return_y + 15), "%.1f MW off%s" % [float(run["duty_w"]) / 1.0e6, _loop_flag(run)], WARN if flagged else color, 10)


## The condenser's centre, on its line above the column's top.
func _condenser_point() -> Vector2:
	return COLUMN_RECT.position + Vector2(COLUMN_RECT.size.x * 0.5, -40)


## The reflux drum (M74), right of the condenser and a little above it.
func _drum_rect() -> Rect2:
	return Rect2(_condenser_point() + Vector2(24, -26), Vector2(54, 20))


## The reboiler under the column's foot, or an empty rect where none is
## drawn: a column held at zero has none (its bottom stage's balance is held
## at zero); one held above zero, partway through a start-up, still has one.
func _reboiler_rect() -> Rect2:
	if _held() and _mw("reboiler_w") <= 0.0:
		return Rect2()
	return Rect2(COLUMN_RECT.position + Vector2(COLUMN_RECT.size.x * 0.5 - 30, COLUMN_RECT.size.y + 10), Vector2(60, 26))


## A drum's or base's level: its vessel, filled from the bottom to its level
## (0–1 of its working volume), the fill in warning when it runs dry, in
## alarm when full, the outline in warning while its level loop asks past its
## ceiling (§79.6).
func _draw_level(rect: Rect2, level: float, limit: String, at_max: bool) -> void:
	draw_rect(rect, Color(0.05, 0.05, 0.07))
	var share := clampf(level, 0.0, 1.0)
	var fill := Rect2(rect.position + Vector2(0, rect.size.y * (1.0 - share)), Vector2(rect.size.x, rect.size.y * share))
	draw_rect(fill, _limit_color(limit) if limit != "normal" else COOL)
	draw_rect(rect, WARN if at_max else SHELL, false, 2.0)


## A drum's or base's limit as a colour: dry in warning, full in alarm.
func _limit_color(limit: String) -> Color:
	match limit:
		"dry":
			return WARN
		"full", "backed_up":
			return BAD
	return DIM


## A level loop at its ceiling in words, for the `t=` line; empty while
## neither is.
func _loop_max_words(h: Dictionary) -> String:
	var at: Array[String] = []
	if bool(h["drum_loop_at_max"]):
		at.append("distillate")
	if bool(h["base_loop_at_max"]):
		at.append("reboiler" if not bool(h["reboiler_held"]) else "bottoms")
	return "" if at.is_empty() else "  AT MAX: %s" % ", ".join(at)


## "FLOODING", "DRY" (passing nothing down, M74.4) or "WEEPING" for the tray
## on `stage` (one-based), in that order of precedence, as the engine
## names it; empty where it runs inside its window, or has no tray.
func _tray_trouble(stage: int) -> String:
	for named in _trays_flooding():
		if int(named) == stage:
			return "FLOODING"
	for named in _trays_dry():
		if int(named) == stage:
			return "DRY"
	for named in _trays_weeping():
		if int(named) == stage:
			return "WEEPING"
	return ""


## The trays' readings (M73, §78), top left above the furnace: the spread of
## their share of flood, the holes' least margin over the weep point, the
## downcomers' worst backup, the pressure over the column, and the trays
## flooding or weeping by stage. Nothing on a column without trays.
func _draw_trays() -> void:
	if not _has_trays():
		return
	var at := Vector2(30, 140)
	_text(at, "TRAYS  %d, top down" % _trays().size(), DIM, 14)
	at.y += 20
	var flood_most := _tray_most("flood_fraction")
	_text(at, "flood  %.0f–%.0f %% of jet flood" % [_tray_least("flood_fraction") * 100.0, flood_most * 100.0], BAD if flood_most > 1.0 else INK, 13)
	at.y += 18
	var weep_least := _tray_least("weep_margin")
	_text(at, "holes  %.2f× weep point, least" % weep_least, WARN if weep_least < 1.0 else INK, 13)
	at.y += 18
	var backup := _tray_most("downcomer_backup")
	_text(at, "downcomers  %.0f %% of limit, most" % (backup * 100.0), BAD if backup > 1.0 else INK, 13)
	at.y += 18
	_text(at, "pressure  +%.0f mbar to last tray" % (_tray_span_pa() / 100.0), INK, 13)
	at.y += 22
	var flooding := _trays_flooding()
	var weeping := _trays_weeping()
	var dry := _trays_dry()
	var cold := _stages_not_boiling()
	if flooding.is_empty() and weeping.is_empty() and dry.is_empty() and cold.is_empty():
		_text(at, "every tray inside its window", GOOD, 13)
		return
	if not cold.is_empty():
		_text(at, "NOT BOILING: stages %s send up no vapour" % _stage_ranges(cold), WARN, 13)
		at.y += 18
	if not dry.is_empty():
		_text(at, "DRY: trays %s pass nothing down" % _stage_ranges(dry), WARN, 13)
		at.y += 18
	if not flooding.is_empty():
		_text(at, "FLOODING: trays %s" % _stage_ranges(flooding), BAD, 13)
		at.y += 18
	if not weeping.is_empty():
		_text(at, "WEEPING: trays %s" % _stage_ranges(weeping), WARN, 13)


## A loop's trouble in a few words (M72.3): its cooler at capacity (it
## returns warmer than set), its line short of the flow set. Empty while it
## runs as set.
func _loop_flag(run: Dictionary) -> String:
	var flag := ""
	if run.get("at_capacity", false):
		flag += " AT LIMIT"
	if float(run.get("short_kg_s", 0.0)) > 0.0:
		flag += " SHORT %.0f kg/s" % float(run["short_kg_s"])
	return flag


## Each product: its pipe from its stage, its flow and temperature, and its
## composition as a bar of the slate's cuts.
func _draw_products() -> void:
	var plant: Dictionary = PLANTS[plant_key]
	var draws: Array = _column()["kind"]["draws"]
	var slate: Array = snapshot["slate"]
	var holds := not _holdup().is_empty()
	# The overhead's outlet: the condenser's right side, where a column
	# without a drum sends its distillate.
	var outlet := _condenser_point() + Vector2(14, 0)
	for i in draw_ids.size():
		var edge := _edge(draw_ids[i])
		var stage := int(draws[i]["stage"])
		var y: float
		if stage == 0 and draws[i].get("water", false):
			# The decanter's free water, above the naphtha drawn beside it.
			y = COLUMN_RECT.position.y - 72
		elif stage == 0 and holds:
			# A column that holds liquid draws its distillate from the drum.
			y = _drum_rect().get_center().y
		elif stage == 0:
			y = outlet.y
		elif stage >= _stage_count():
			y = COLUMN_RECT.end.y + 23
		else:
			y = _stage_y(stage - 1)
		var end := Vector2(PRODUCT_X - 8, y)
		if stage == 0 and holds:
			# Out of the drum's right end, straight to its bar.
			draw_line(Vector2(_drum_rect().end.x, y), end, PIPE, 3.0)
		elif stage == 0 and y != outlet.y:
			# The water leaves the condensate's pipe at a tee and rises to
			# its own line; both start at the condenser.
			var tee := Vector2(COLUMN_RECT.end.x + 14, outlet.y)
			draw_polyline(PackedVector2Array([outlet, tee, Vector2(tee.x, y), end]), PIPE, 3.0)
			draw_circle(tee, 3.5, PIPE)
		elif stage == 0:
			draw_line(outlet, end, PIPE, 3.0)
		elif stage >= _stage_count():
			# The bottoms: out of the reboiler's side, or, on a column
			# without one, down from the column's foot.
			var reboiler := _reboiler_rect()
			if reboiler.has_area():
				draw_line(Vector2(reboiler.end.x, y), end, PIPE, 3.0)
			else:
				var foot := Vector2(COLUMN_RECT.get_center().x, COLUMN_RECT.end.y)
				draw_polyline(PackedVector2Array([foot, Vector2(foot.x, y), end]), PIPE, 3.0)
		else:
			draw_line(Vector2(COLUMN_RECT.end.x, y), end, PIPE, 3.0)
		var fractions: Array = edge["stream"]["composition"]["mass_fractions"]
		var x := PRODUCT_X
		for c in fractions.size():
			var width := BAR_WIDTH * float(fractions[c])
			draw_rect(Rect2(Vector2(x, y - 8), Vector2(width, 16)), CUT_COLORS[c % CUT_COLORS.size()])
			x += width
		draw_rect(Rect2(Vector2(PRODUCT_X, y - 8), Vector2(BAR_WIDTH, 16)), SHELL, false, 1.0)
		# A product cut back (M67.1) is named in warning, with how far it is cut.
		var cut := _cut_back()
		if not pump_ids.is_empty() and not _pump_on(i):
			_text(Vector2(PRODUCT_X + BAR_WIDTH + 8, y - 2), "%s  pump off" % plant["draws"][i][1], WARN, 13)
		elif cut.has(i):
			_text(Vector2(PRODUCT_X + BAR_WIDTH + 8, y - 2), "%s  %s" % [plant["draws"][i][1], _cut_words(cut[i])], WARN, 13)
		else:
			_text(Vector2(PRODUCT_X + BAR_WIDTH + 8, y - 2), plant["draws"][i][1], INK, 13)
		_text(
			Vector2(PRODUCT_X + BAR_WIDTH + 8, y + 12),
			"%.1f kg/s  %s" % [float(edge["stream"]["mass_flow"]), _c(float(edge["stream"]["temperature"]))],
			DIM,
			12
		)
	if plant.has("reactor"):
		_draw_reactor_line(plant["reactor"])
	# The legend: the slate's cuts, lightest first, three to a row.
	for c in _cuts_shown():
		var at := Vector2(PANEL_X + (c % 3) * 112, 84 + (c / 3) * 16)
		draw_rect(Rect2(at, Vector2(12, 12)), CUT_COLORS[c % CUT_COLORS.size()])
		_text(at + Vector2(16, 11), str(slate[c]["name"]).replace("_", " "), DIM, 11)


## How many of the slate's members the legend names: all, but for those the
## plant lists as `absent` from its column, which end its slate.
func _cuts_shown() -> int:
	return snapshot["slate"].size() - PLANTS[plant_key].get("absent", []).size()


## On a plant whose gas oil feeds a reactor (M91.6): what the reactor does with
## it, under the gas oil's bar. Snapshot fields only; the bed's trip in red once
## it fired, the gas oil sent to its tank in warning.
func _draw_reactor_line(reactor: Dictionary) -> void:
	var at := Vector2(PRODUCT_X, 442.0)
	var bed: Dictionary = _node(sim.node_id(reactor["bed"]))["kind"]["bed"]
	var fired := false
	for trip in snapshot.get("trips", []):
		if trip["name"] == reactor["trip"]:
			fired = trip["state"]["status"] == "tripped"
	var spill := float(_edge(sim.edge_id(reactor["divert"]))["stream"]["mass_flow"])
	_text(at, "→ THE REACTOR (Enter: the map, then Enter on it)", DIM, 12, PANEL_X - PRODUCT_X - 12.0)
	_text(at + Vector2(0, 17), "bed %s%s" % [_c(float(bed["temperature"])), "   TRIPPED" if fired else ""], BAD if fired else INK, 13)
	_text(
		at + Vector2(0, 33),
		"feed drum %.2f m   charge %.1f kg/s" % [_reactor_drum_m(reactor), float(_edge(sim.edge_id(reactor["charge"]))["stream"]["mass_flow"])],
		INK, 13
	)
	if spill > 0.01:
		_text(at + Vector2(0, 49), "%.1f kg/s to its tank, uncracked" % spill, WARN, 13)


## The feed drum's level [m], as the level loop on it measures it.
func _reactor_drum_m(reactor: Dictionary) -> float:
	var drum := sim.node_id(reactor["drum"])
	for control in snapshot.get("controls", []):
		if control["watches"].has("node") and int(control["watches"]["node"]) == drum and control.has("measurement"):
			return float(control["measurement"]["m"])
	return NAN


## The right-hand panel: the column's books.
func _draw_panel() -> void:
	# Below the slate's legend, three cuts to a row.
	var y := 108.0 + ceili(_cuts_shown() / 3.0) * 16.0
	_text(Vector2(PANEL_X, y), "COLUMN", DIM)
	y += 24
	_text(Vector2(PANEL_X, y), "feed            %s" % _c(_feed_k()), INK)
	y += 22
	_text(Vector2(PANEL_X, y), "flashes          %5.1f %%" % (_flash() * 100.0), WARN if _flash() > 0.0 else INK)
	y += 22
	var raised := _raised()
	if _reflux_is_result():
		_text(Vector2(PANEL_X, y), "reflux ran      %6.3f  (a result)" % _reflux_ran(), INK)
		y += 18
		if _mw("reboiler_w") > 0.0:
			_text(Vector2(PANEL_X + 12, y), "reboiler held: the heat sets the reflux", DIM, 13)
		else:
			_text(Vector2(PANEL_X + 12, y), "no reboiler: the feed's heat sets it", DIM, 13)
	else:
		_text(Vector2(PANEL_X, y), "reflux set      %6.2f" % _reflux_set(), INK)
		y += 22
		_text(Vector2(PANEL_X, y), "reflux ran      %6.3f" % _reflux_ran(), WARN if raised else INK)
	if raised:
		y += 18
		_text(Vector2(PANEL_X + 12, y), "the feed brings more heat than", WARN, 13)
		y += 16
		_text(Vector2(PANEL_X + 12, y), "the setting carries out: it rose", WARN, 13)
	y += 22
	_text(Vector2(PANEL_X, y), "condenser      %6.2f MW" % _mw("condenser_w"), INK)
	y += 22
	if _held():
		_text(Vector2(PANEL_X, y), "reboiler       %6.2f MW  held" % _mw("reboiler_w"), INK)
	else:
		_text(Vector2(PANEL_X, y), "reboiler       %6.2f MW  free" % _mw("reboiler_w") if PLANTS[plant_key].has("reboiler") else "reboiler       %6.2f MW" % _mw("reboiler_w"), INK)
	y += 22
	# A hold the column declined (M66.2): it keeps the duty it ran at.
	if not _declined().is_empty():
		_text(Vector2(PANEL_X + 12, y - 4), "asked %.2f MW: DECLINED, kept the duty it ran at" % (float(_declined()["asked_w"]) / 1.0e6), WARN, 13)
		y += 18
	# Products cut back (M67.1): their trays could not supply their shares.
	if not _cut_back().is_empty():
		_text(Vector2(PANEL_X + 12, y - 4), "products cut back: their trays are short of liquid", WARN, 13)
		y += 18
	if _holds_liquid():
		y = _draw_holdup_panel(y)
	if steam_valve_id >= 0:
		_text(Vector2(PANEL_X, y), "steam          %6.3f kg/s (%.0f %%)" % [_steam_kg_s(), _steam_opening() * 100.0], STEAM)
		y += 22
		var stages := _stage_temperatures()
		if not stages.is_empty():
			_text(Vector2(PANEL_X, y), "bottom          %s" % _c(float(stages[-1])), INK)
			y += 22
	var total := 0.0
	for pumparound in _pumparounds():
		total += float(pumparound["duty"])
	if PLANTS[plant_key].has("pumparound_mw"):
		_text(Vector2(PANEL_X, y), "pumparounds    %6.2f MW (%.1f each)" % [total / 1.0e6, _pumparound_mw()], COOLER)
		y += 22
	elif not _pumparounds().is_empty():
		_text(Vector2(PANEL_X, y), "pumparounds    %6.2f MW (%.0f %%)" % [total / 1.0e6, _pumparound_scale() * 100.0], COOLER)
		y += 22
	if _has_loops():
		var taken := 0.0
		var flagged := false
		for run in _loop_runs():
			taken += float(run["duty_w"])
			flagged = flagged or _loop_flag(run) != ""
		_text(Vector2(PANEL_X, y), "loops          %6.2f MW (%.0f %%, return %+.0f K)" % [taken / 1.0e6, _loops_flow_share() * 100.0, _loops_return_k()], COOLER)
		y += 22
		if flagged:
			_text(Vector2(PANEL_X + 12, y - 4), "a loop runs short of its setting: see it on the column", WARN, 13)
			y += 18

	y += 18
	if PLANTS[plant_key].has("overhead"):
		y = _draw_overhead_panel(y)
	else:
		_text(Vector2(PANEL_X, y), "FURNACE", DIM)
		y += 24
		_text(Vector2(PANEL_X, y), "fired          %6.2f MW" % (_duty_w() / 1.0e6), FLAME if _duty_w() > 0.0 else INK)
		y += 22
		_text(Vector2(PANEL_X, y), "up the stack   %6.2f MW" % (float(_node(furnace_id).get("flue_loss_w", 0.0)) / 1.0e6), INK)
		y += 22
		_text(Vector2(PANEL_X, y), "coil           %s" % _c(_coil_k()), INK)

	var plant: Dictionary = PLANTS[plant_key]
	if _untested() and not plant.has("pressure_loop"):
		# Kept short, so it ends above the message line (§84.7).
		y += 24
		_text(Vector2(PANEL_X, y), "KEY LIMITS — NOT TESTED ON THIS PLANT", WARN)
		y += 18
		_text(Vector2(PANEL_X, y), "furnace  %.0f–%.0f MW    reflux  %.1f–%.1f" % [plant["furnace_mw"][0], plant["furnace_mw"][1], plant["reflux"][0], plant["reflux"][1]], DIM, 14)
		y += 18
		_text(
			Vector2(PANEL_X, y),
			"loops  %.0f–%.0f %%, return %+.0f to %+.0f K" % [
				plant["loop_flow"][0] * 100.0, plant["loop_flow"][1] * 100.0, plant["loop_return_k"][0], plant["loop_return_k"][1]
			],
			DIM,
			14
		)
		y += 18
		_text(Vector2(PANEL_X, y), "reboiler held  %.0f–%.0f MW, or free" % [plant["reboiler_mw"][0], plant["reboiler_mw"][1]], DIM, 14)
		return
	y += 24 if plant.has("pressure_loop") else 40
	_text(Vector2(PANEL_X, y), "KEY LIMITS — NOT TESTED ON THIS PLANT" if _untested() else "SAFE RANGE OF THE KEYS", WARN if _untested() else DIM)
	y += 22
	if plant.has("pressure_loop"):
		# Three lines, so the panel ends above the legend (M89.3).
		_text(Vector2(PANEL_X, y), "furnace %.0f–%.0f MW, its loop %.0f–%.0f °C   reflux %.1f–%.0f" % [
			plant["furnace_mw"][0], plant["furnace_mw"][1], plant["outlet_c"][0], plant["outlet_c"][1], plant["reflux"][0], plant["reflux"][1]
		], DIM, 14)
		y += 18
		_text(Vector2(PANEL_X, y), "loops %.0f–%.0f %%, %+.0f/%+.0f K   reboiler held %.0f–%.0f MW, free" % [
			plant["loop_flow"][0] * 100.0, plant["loop_flow"][1] * 100.0, plant["loop_return_k"][0], plant["loop_return_k"][1],
			plant["reboiler_mw"][0], plant["reboiler_mw"][1]
		], DIM, 14)
		y += 18
		_text(Vector2(PANEL_X, y), "water %.0f–%.0f °C, %.0f–%.0f %% of its flow   feed %.0f–%.0f %%%s" % [
			plant["water_c"][0], plant["water_c"][1], plant["water_share"][0] * 100.0, plant["water_share"][1] * 100.0,
			plant["feed_share"][0] * 100.0, plant["feed_share"][1] * 100.0,
			"  gas %.0f–%.0f %%" % plant["light_gas_pct"] if crude_id >= 0 else ""
		], DIM, 14)
		return
	if not region.is_empty():
		_text(Vector2(PANEL_X, y), "measured, each key's edge set by the others:", DIM, 14)
		y += 18
	var low: float = plant["furnace_mw"][0]
	_text(Vector2(PANEL_X, y), ("furnace  %.0f–%.0f MW" if low == roundf(low) else "furnace  %.1f–%.0f MW") % [low, plant["furnace_mw"][1]], DIM, 14)
	if plant.has("reflux"):
		y += 18
		_text(Vector2(PANEL_X, y), "reflux   %.1f–%.1f" % [plant["reflux"][0], plant["reflux"][1]], DIM, 14)
	if plant.has("steam"):
		y += 18
		_text(Vector2(PANEL_X, y), "steam valve  %.0f–%.0f %%" % [plant["steam"][0] * 100.0, plant["steam"][1] * 100.0], DIM, 14)
	if plant.has("pumparound_mw"):
		y += 18
		_text(Vector2(PANEL_X, y), "pumparounds  %.0f–%.0f MW each" % [plant["pumparound_mw"][0], plant["pumparound_mw"][1]], DIM, 14)
	if plant.has("pumparounds"):
		y += 18
		_text(
			Vector2(PANEL_X, y),
			"pumparounds  %.0f–%.0f %%" % [plant["pumparounds"][0] * 100.0, plant["pumparounds"][1] * 100.0],
			DIM,
			14
		)
	if plant.has("loop_flow"):
		y += 18
		_text(
			Vector2(PANEL_X, y),
			"loops  %.0f–%.0f %%, return %+.0f to %+.0f K" % [
				plant["loop_flow"][0] * 100.0, plant["loop_flow"][1] * 100.0, plant["loop_return_k"][0], plant["loop_return_k"][1]
			],
			DIM,
			14
		)
	if plant.has("reboiler_mw"):
		y += 18
		_text(Vector2(PANEL_X, y), "reboiler held  %.0f–%.0f MW, or free" % [plant["reboiler_mw"][0], plant["reboiler_mw"][1]], DIM, 14)
	if plant.has("held_limits"):
		y += 18
		_text(Vector2(PANEL_X, y), "reboiler held: furnace to %.1f MW, steam up only," % _held_limit("furnace_min", 0.0), DIM, 14)
		y += 18
		_text(Vector2(PANEL_X, y), "  the pumparounds to %.0f %%" % (_held_limit("pumparounds_max", 0.0) * 100.0), DIM, 14)


## The panel's lines for a column that holds liquid (M74, §79): what it holds,
## which stream holds each level, the drum's and base's levels and limits,
## and a level loop at its ceiling. Returns the next line's y.
func _draw_holdup_panel(y: float) -> float:
	var h := _holdup()
	if h.is_empty():
		return y
	_text(Vector2(PANEL_X, y), "holds          %6.1f t  (trays, drum, base)" % (_held_kg() / 1000.0), INK)
	y += 18
	var scheme := "the distillate holds the drum, the bottoms the base" if bool(h["reboiler_held"]) else "the distillate holds the drum, the reboiler the base"
	_text(Vector2(PANEL_X + 12, y), scheme, DIM, 13)
	y += 22
	for vessel in [["drum", "drum_level", "drum_limit", "drum_loop_at_max", "the distillate"], ["base", "base_level", "base_limit", "base_loop_at_max", "the reboiler" if not bool(h["reboiler_held"]) else "the bottoms"]]:
		var limit := str(h[vessel[2]])
		var words: String = {"normal": "", "dry": "DRY: its outflow cut to what it holds", "full": "FULL: the excess goes to slop, off-spec", "backed_up": "BACKED UP: its drain shut, the excess floods the condenser"}[limit]
		_text(Vector2(PANEL_X, y), "%-14s %5.0f %%" % [vessel[0], float(h[vessel[1]]) * 100.0], _limit_color(limit) if limit != "normal" else INK)
		y += 18
		# What the limit does, on its own line: beside the level it ran off
		# the window.
		if words != "":
			_text(Vector2(PANEL_X + 12, y - 2), words, _limit_color(limit), 13)
			y += 18
		if bool(h[vessel[3]]):
			_text(Vector2(PANEL_X + 12, y - 2), "%s at its maximum: the level runs on" % vessel[4], WARN, 13)
			y += 18
	return y + 4


## A line of text. One too long for the space to its right — the window's edge,
## or `width` where something is drawn beside it — is drawn smaller rather than
## over its neighbour or off the screen.
func _text(at: Vector2, text: String, color: Color, size: int = 16, width: float = -1.0) -> void:
	Screen.text(self, at, text, color, size, width)


func _halt(reason: String) -> void:
	halted = reason
	push_error("column: %s" % reason)
	print("column: HALTED — %s" % reason)


## Enter (M84): the map, on this same plant as it stands.
func _to_map() -> void:
	Screen.open_running(get_tree(), Screen.MAP)


## Opened by Enter on the map (M84): take over the plant running, which must
## be one of this screen's own. False when it was not opened so.
func _took_over() -> bool:
	if not Screen.chosen_running(get_tree()):
		return false
	auto_run = false
	shots_dir = ""
	var key := Screen.key_for(PLANTS, running.scenario)
	if key == "":
		_halt("the plant running (%s) is not one this screen draws" % running.scenario)
		return true
	_load(key, false)
	return true
