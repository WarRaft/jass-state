# jass-state

A Warcraft III map script taken apart and run with no game: its functions
matched by what they do ([`tree`](src/tree.rs)), its `config` and `main`
run on [jass-vm](../jass-vm) with a host that has no game, leaving a
virtual map ([`host`](src/host.rs)), and two scripts compared by what they
leave, whatever their order and names ([`compare`](src/compare.rs)).
Used by wc3-mcp's `jass_tree` and `jass_state`.

## At a glance

- `state_with(common, blizzard, script, &Game)` → `State`: objects (named
  by the global holding them, else the call that made them, with every
  call on each), calls on nothing (`world`), globals' values, problems,
  what's still pending. `Game`: `seconds` of the game's time after main,
  `seats` (players, `Seat`), `chat` (`Said`).
- `renames(here, there)`: the names `there` has for what `here` names
  otherwise; `State::renamed`; `families(texts)`; `compare(here, there,
  keep_machinery, &families)` → `Comparison`.
- `functions` / `functions_as(text, Options, dialect)`: each function's
  calls, references, reads, sets, callers, anonymized tree and hash;
  `line_diff`.
- Tests: `cargo test` (`src/tests.rs`, with small common.j pieces of
  their own).

## Rules

- **A host without the game.** It keeps what natives were asked and what
  a script can read back (objects, globals, timers, triggers, groups,
  hashtables, players, chat as input); what else the game would do is
  worked out here only as far as Status says.
- **Order and handle numbers never matter**: objects are named by what made
  them and what was done to them; enumerations go by place, not making.
- **The game's JASS, strict**: a map's `war3map.j` is read and compiled as
  the game reads it (`wc3_build::bytecode::strict`; `this` is a name).

## Status

- Done: objects and calls, hashtables, units, destructables, items and
  their enumerations, groups and forces, time (timers, timer events,
  waits), deaths and regions, players, chat; comparisons with renames,
  machinery left out, objects made alike paired, struct instances paired.
- Not modelled: a player leaving, attacks, casts, items picked, orders,
  abilities.

## Reference: the host and the comparison

`wc3_build::bytecode::strict` of common.j, Blizzard.j
and the script, run on jass-vm (globals, `config`, `main`, then
`seconds` of the game's time) with `Virtual`, a host with no game: an
object per native that makes one, named at the end by the global
holding it, else by the call that made it (objects inside by their
names), the same names told apart by what was done to them (`#1`,
`#2`), so order and handle numbers never matter; a call goes on its
first object, else on nothing (`world`). Natives that read (`Get*`,
`Convert*`, `Is*`, `Player` ...) give one object per call; numbers and
strings worked out (`StringHash` the game's: jass-rs `string_hash`),
`GetRandom*` the lowest, the rest zero.
- **Hashtables** keep values by table, parent and child key, and kind
  (integer, real, boolean, string, handle apart, as the game: `LoadInteger`
  after `SaveReal` gives 0): `Save*`, `Load*`, `HaveSaved*`,
  `RemoveSaved*`, `FlushChildHashtable`, `FlushParentHashtable`. A save
  is also a call on the table (its state).
- **The map:** units, destructables, items (type, owner, place,
  facing, alive; `CreateUnit*`, `Kill*`, `Remove*`, `SetUnitX` ...),
  locations, rects (`GetWorldBounds` everything: the bounds aren't
  known). Enumerations find them (`GroupEnumUnitsOfPlayer`, `...InRect`,
  `...InRange(OfLoc)`, `...Counted`, `EnumDestructablesInRect`,
  `EnumItemsInRect`; filters run, the group emptied first) in the
  order of their places (x, y, type), never of their making: a build
  may make them in another order. A unit's life 100 alive, 0 dead; of
  its types only dead is known.
- **Groups and forces** keep members (`ForGroup`, `ForForce`,
  `FirstOfGroup` ...); their calls and letting temporaries go
  (`DestroyGroup`, `RemoveLocation` ...) and enumerations' calls aren't
  the state (`bookkeeping`): a group a map's global holds (not
  Blizzard.j's `bj_`) shows its members at the end.
- **Time:** a queue by time, then order: timers (`TimerStart`, pause,
  resume, elapsed, remaining, `GetExpiredTimer`), triggers' timer
  events (`TriggerRegisterTimerEvent`, `...ExpireEvent`), threads
  waking from `TriggerSleepAction`; triggers fired by events run their
  conditions, then actions, unless disabled (`GetTriggeringTrigger`).
  `pending`: what's still to come. 2,000,000 events at most.
- **Deaths and regions:** triggers registered for a unit's death
  (`TriggerRegisterUnitEvent` with `EVENT_UNIT_DEATH`), a player's
  units' (`TriggerRegisterPlayerUnitEvent` with
  `EVENT_PLAYER_UNIT_DEATH`, its filter run), a widget's
  (`TriggerRegisterDeathEvent`: a destructable's, the item tables'), a
  region entered or left (`TriggerRegisterEnterRegion`, `...Leave...`;
  regions of rects and 32-cells: `RegionAddRect`, `RegionAddCell` ...).
  A death is `KillUnit`, `KillDestructable` or life set to 0
  (`SetUnitState` of `UNIT_STATE_LIFE`, `SetWidgetLife`,
  `SetDestructableLife`), once; entering is a unit made inside or
  moved over the edge (`SetUnitPosition`, `SetUnitX` ...). They fire in
  the order registered, after the call that caused them, with their
  responses (`GetTriggerUnit`, `GetDyingUnit`, `GetEnteringUnit`,
  `GetLeavingUnit`, `GetTriggerWidget`, `GetTriggerDestructable`,
  `GetTriggeringRegion`, `GetTriggerPlayer`, `GetTriggerEventId`;
  null outside an event, `GetKillingUnit` always: nothing here kills).
- **Players** (`players`, [`Seat`]: a number is a user named
  `Player N`, or `{id, name, computer}`): theirs are `PLAYING`
  (`GetPlayerSlotState`, the object `ConvertPlayerSlotState(1)` gives),
  a user's or a computer's (`GetPlayerController`), named so
  (`GetPlayerName`); `GetLocalPlayer` is the first user (player 0 with
  none). Every other slot is `EMPTY`, a user's. None by default.
- **Chat** (`chat`, [`Said`]: `{at, player, text}`, a user in
  `players`, `at` within `seconds`): queued after main (after what main
  set up for that time, in the order given); each message fires its
  player's `TriggerRegisterPlayerChatEvent`s it matches (exact: the
  whole message, else a part; the case ignored; `""` any), in the order
  registered, with `GetTriggerPlayer`, `GetEventPlayerChatString` (what
  was typed), `GetEventPlayerChatStringMatched` (what it matched) and
  `GetTriggerEventId` `ConvertPlayerEvent(96)`; `""` outside one. The
  case ignored is the community's word, not checked in Game.dll yet.
- **Not modelled:** the other events of the game (a player leaves, a
  unit is attacked, casts, picks an item), orders, abilities.
- **`with`, compared** (`compare`): first the names `with` has for
  what `path` names otherwise (`renames`: two builds' private names,
  `Lib__x` / `Lib_x`), paired by the functions whose `anonymize=all`
  trees are the same (a function of the same name in both, or the one
  function of its tree among those in one script only, or among those
  of one tree the one named alike but for underscores), their trees'
  `G`/`F` names by place, each with the one it's paired with most, both
  ways, never a name both declare; in rounds (a pair found tells the
  functions it names apart) till nothing new; last, of the names left,
  one alike but for underscores, the only one so on each side (a
  constant no paired function reads). `with`'s state is said with those
  names (outside strings, and a string that's a name whole).
  Objects made alike (`X #1`, `X #2`) are paired by their calls with the
  numbers taken out, whatever their numbers, the rest by order (other
  calls), and globals holding them compared through that pairing. A
  build's machinery (`machinery`: JassHelper's `si__`, `st__`, `sa__`,
  `f__`, `jasshelper__`, wc3-build's `wcb__`; globals, the objects
  they hold and those made of its functions, `Condition(function
  sa__S_m)`) is left out unless asked; struct instances are paired
  (`pair_instances`): families from the scripts (`families`: each
  `s__S_deallocate` and the free list `si__R_V` it reads or sets; an
  array member's array, `s__S_f[x * k + ...]`, not an instance's own),
  each live instance (`si__R_V[i]` -1, up to `si__R_I`) a record of its
  fields `s__S_f[i]` (not its type: builds number types otherwise);
  records aligned in making order (Myers' diff), first by what isn't an
  integer, then by all with there's instances said as here's, those
  left between paired by what isn't an integer (a counter differs after
  one made in one only); which family a field's or global's integers are
  is voted (the family whose pairing says more than half of those that
  differ), in rounds till nothing changes. `instances` gives each
  family's counts, how many paired are renumbered, those in one only;
  globals compare there's under here's numbers. `renames: false` compares the
  names as they are.

**Found with it (2026-12-15), Diablo III beta, World Editor's
`war3map.j` against wc3-build's:** the same 17,058 objects, world
calls and globals after 10 minutes of the game's time (units
enumerated, timers run), but for: 11 units' facing in the
third decimal (`269.642` World Editor, `269.643` ours; over the 108
Blizzard maps 1.5% of facings, always a value on the half: World Editor
prints from its own degrees, not from the `.doo`'s radians, and no
formula of the radians gives its digits); 12 `ForGroupBJ` of a new group
lowered to a `FirstOfGroup` loop with the group destroyed (the build's
leak fix), 4 globals of its own for the same in destructable
enumerations.
