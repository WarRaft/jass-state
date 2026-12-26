use std::collections::HashMap;

use super::*;
use crate::compare::{align, renamed};

/// The state in a game with every slot empty.
fn state(common: &[u8], blizzard: &[u8], script: &[u8], seconds: f64) -> Result<State, String> {
    state_with(common, blizzard, script, &Game { seconds, ..Default::default() })
}

const WE: &str = "
globals
    integer udg_n = 0
    trigger gg_trg_T = null
endglobals
function Trig_T_Func001C takes nothing returns boolean
    if ( not ( udg_n == 1 ) ) then
        return false
    endif
    return true
endfunction
function Trig_T_Actions takes nothing returns nothing
    local unit u = null
    if ( Trig_T_Func001C() ) then
        set udg_n = ( udg_n + 1 )
    else
    endif
    set u = null
endfunction
function InitTrig_T takes nothing returns nothing
    set gg_trg_T = CreateTrigger(  )
    call TriggerAddAction( gg_trg_T, function Trig_T_Actions )
endfunction
";

const BUILT: &str = "
globals
    integer udg_n = 0
    trigger gg_trg_T = null
endglobals
function Trig_T_Actions takes nothing returns nothing
    local unit x
    if udg_n == 1 then
        set udg_n = udg_n + 1
    endif
endfunction
function main takes nothing returns nothing
    set gg_trg_T = CreateTrigger()
    call TriggerAddAction(gg_trg_T, function Trig_T_Actions)
endfunction
";

const ON: Options = Options { all: false, inline: true, nulls: false };

#[test]
fn a_functions_calls_refs_and_callers() {
    let f = functions(WE, ON).unwrap();
    let init = f.iter().find(|f| f.name == "InitTrig_T").unwrap();
    assert_eq!(init.api, ["CreateTrigger", "TriggerAddAction"]);
    assert_eq!(init.refs, ["Trig_T_Actions"]);
    assert_eq!(init.sets, ["gg_trg_T"]);
    let actions = f.iter().find(|f| f.name == "Trig_T_Actions").unwrap();
    assert_eq!(actions.calls, ["Trig_T_Func001C"]);
    assert_eq!(actions.callers, ["InitTrig_T"]);
    assert_eq!(actions.reads, ["udg_n"]);
}

#[test]
fn world_editors_and_a_builds_actions_are_one_tree() {
    let (a, b) = (functions(WE, ON).unwrap(), functions(BUILT, ON).unwrap());
    let get = |l: &[Function]| l.iter().find(|f| f.name == "Trig_T_Actions").unwrap().tree.clone();
    assert_eq!(get(&a), get(&b), "{}\n---\n{}", get(&a), get(&b));
    assert_eq!(get(&a), "function takes nothing returns nothing\n    local unit L0\n    if (udg_n == 1) then\n        set udg_n = (udg_n + 1)\n    endif");
    // Without inlining, the call is there.
    let plain = functions(WE, Options { inline: false, ..ON }).unwrap();
    assert!(get(&plain).contains("Trig_T_Func001C()"));
}

#[test]
fn guards_fold_into_one_value() {
    let src = "function C takes nothing returns boolean
    if not (udg_a) then
        return false
    endif
    if (udg_b) then
        return true
    endif
    return false
endfunction
function U takes nothing returns boolean
    return C()
endfunction";
    let f = functions(src, ON).unwrap();
    assert_eq!(f[1].tree.lines().nth(1).unwrap().trim(), "return (udg_a and udg_b)");
}

#[test]
fn anonymized_all_takes_globals_and_functions_out() {
    let f = functions(WE, Options { all: true, ..ON }).unwrap();
    let init = f.iter().find(|f| f.name == "InitTrig_T").unwrap();
    assert_eq!(init.tree, "function takes nothing returns nothing\n    set G0 = CreateTrigger()\n    call TriggerAddAction(G0, function F0)");
}

#[test]
fn lines_differ_as_a_unified_diff_would() {
    assert_eq!(line_diff("a\nb\nc", "a\nx\nc"), [" a", "-b", "+x", " c"]);
}

const COMMON: &str = "
type agent extends handle
type player extends agent
type unit extends agent
type trigger extends agent
type triggeraction extends handle
native Player takes integer number returns player
native GetPlayerId takes player whichPlayer returns integer
native CreateUnit takes player id, integer unitid, real x, real y, real face returns unit
native SetUnitColor takes unit u, integer c returns nothing
native CreateTrigger takes nothing returns trigger
native TriggerAddAction takes trigger whichTrigger, code actionFunc returns triggeraction
native TriggerExecute takes trigger whichTrigger returns nothing
native SetCameraBounds takes real x returns nothing
native I2S takes integer i returns string
";

fn script(order: &[&str]) -> String {
    format!(
        "globals
    integer udg_n = 0
    string udg_s = null
    unit array udg_u
    trigger gg_trg_T = null
endglobals
function Act takes nothing returns nothing
    set udg_n = udg_n + GetPlayerId(Player(3))
    set udg_s = I2S(udg_n)
endfunction
function config takes nothing returns nothing
endfunction
function main takes nothing returns nothing
{}
    set gg_trg_T = CreateTrigger()
    call TriggerAddAction(gg_trg_T, function Act)
    call TriggerExecute(gg_trg_T)
endfunction
",
        order.join("\n")
    )
}

#[test]
fn a_scripts_virtual_map() {
    let s = state(COMMON.as_bytes(), b"", script(&["    set udg_u[2] = CreateUnit(Player(0), 1, 1.0, 2.0, 0.0)", "    call SetUnitColor(udg_u[2], 3)", "    call SetCameraBounds(1.0)"]).as_bytes(), 0.0).unwrap();
    assert!(s.problems.is_empty(), "{:?}", s.problems);
    // Named by the global holding it.
    assert_eq!(s.objects["udg_u[2]"], ["SetUnitColor(udg_u[2], 3)"]);
    assert_eq!(s.objects["gg_trg_T"], ["TriggerAddAction(gg_trg_T, function Act)"]);
    assert_eq!(s.world, ["SetCameraBounds(1.0)"]);
    // The trigger's action ran.
    assert_eq!(s.globals["udg_n"], "3");
    assert_eq!(s.globals["udg_s"], "\"3\"");
    assert_eq!(s.globals["udg_u[2]"], "udg_u[2]");
    assert!(!s.globals.contains_key("udg_u[0]"));
}

#[test]
fn order_doesnt_change_the_state_but_a_value_does() {
    let a = ["    call SetCameraBounds(1.0)", "    set udg_u[0] = CreateUnit(Player(0), 1, 1.0, 2.0, 0.0)", "    set udg_u[1] = CreateUnit(Player(1), 1, 1.0, 2.0, 0.0)"];
    let b = [a[2], a[0], a[1]];
    let run = |l: &[&str]| state(COMMON.as_bytes(), b"", script(l).as_bytes(), 0.0).unwrap();
    let (x, y) = (run(&a), run(&b));
    assert_eq!(x.objects, y.objects);
    assert_eq!(x.globals, y.globals);
    let z = run(&[a[0], a[1], "    call SetUnitColor(CreateUnit(Player(1), 1, 1.0, 2.5, 0.0), 1)"]);
    assert_ne!(x.objects, z.objects);
}

const GROUPS: &str = "
type agent extends handle
type player extends agent
type unit extends agent
type group extends agent
native Player takes integer number returns player
native CreateUnit takes player id, integer unitid, real x, real y, real face returns unit
native CreateGroup takes nothing returns group
native GroupAddUnit takes group g, unit u returns nothing
native GroupRemoveUnit takes group g, unit u returns nothing
native FirstOfGroup takes group g returns unit
native ForGroup takes group g, code c returns nothing
native GetEnumUnit takes nothing returns unit
native KillUnit takes unit u returns nothing
";

#[test]
fn groups_hold_their_units() {
    let s = state(GROUPS.as_bytes(), b"", b"globals
    integer udg_n = 0
endglobals
function Kill takes nothing returns nothing
    call KillUnit(GetEnumUnit())
    set udg_n = udg_n + 1
endfunction
function config takes nothing returns nothing
endfunction
function main takes nothing returns nothing
    local group g = CreateGroup()
    local unit u
    call GroupAddUnit(g, CreateUnit(Player(0), 1, 0.0, 0.0, 0.0))
    call GroupAddUnit(g, CreateUnit(Player(0), 2, 0.0, 0.0, 0.0))
    call ForGroup(g, function Kill)
    loop
        set u = FirstOfGroup(g)
        exitwhen u == null
        call GroupRemoveUnit(g, u)
    endloop
endfunction
", 0.0).unwrap();
    assert!(s.problems.is_empty(), "{:?}", s.problems);
    assert_eq!(s.globals["udg_n"], "2");
    assert!(s.objects["CreateUnit(Player(0), 2, 0.0, 0.0, 0.0)"].contains(&"KillUnit(CreateUnit(Player(0), 2, 0.0, 0.0, 0.0))".to_string()));
}

#[test]
fn objects_made_alike_are_told_apart_by_what_was_done() {
    let run = |order: [&str; 2]| state(GROUPS.as_bytes(), b"", format!("function config takes nothing returns nothing
endfunction
function main takes nothing returns nothing
    call {}
    call {}
endfunction
", order[0], order[1]).as_bytes(), 0.0).unwrap();
    let (a, b) = ("KillUnit(CreateUnit(Player(0), 1, 0.0, 0.0, 0.0))", "GroupAddUnit(CreateGroup(), CreateUnit(Player(0), 1, 0.0, 0.0, 0.0))");
    assert_eq!(run([a, b]).objects, run([b, a]).objects);
}

const WORLD: &str = "
type agent extends handle
type player extends agent
type widget extends agent
type unit extends widget
type destructable extends widget
type group extends agent
type rect extends agent
type boolexpr extends agent
type conditionfunc extends boolexpr
type filterfunc extends boolexpr
type timer extends agent
type trigger extends agent
type triggeraction extends handle
type event extends agent
native Player takes integer number returns player
native CreateUnit takes player id, integer unitid, real x, real y, real face returns unit
native KillUnit takes unit u returns nothing
native SetUnitX takes unit u, real x returns nothing
native GetUnitTypeId takes unit u returns integer
native CreateGroup takes nothing returns group
native ForGroup takes group g, code c returns nothing
native GetEnumUnit takes nothing returns unit
native GetFilterUnit takes nothing returns unit
native Filter takes code func returns filterfunc
native Condition takes code func returns conditionfunc
native Rect takes real minx, real miny, real maxx, real maxy returns rect
native GroupEnumUnitsOfPlayer takes group whichGroup, player whichPlayer, boolexpr filter returns nothing
native GroupEnumUnitsInRect takes group whichGroup, rect r, boolexpr filter returns nothing
native GroupEnumUnitsInRange takes group whichGroup, real x, real y, real radius, boolexpr filter returns nothing
native CreateDestructable takes integer objectid, real x, real y, real face, real scale, integer variation returns destructable
native EnumDestructablesInRect takes rect r, boolexpr filter, code actionFunc returns nothing
native GetEnumDestructable takes nothing returns destructable
native KillDestructable takes destructable d returns nothing
native CreateTimer takes nothing returns timer
native TimerStart takes timer whichTimer, real timeout, boolean periodic, code handlerFunc returns nothing
native PauseTimer takes timer whichTimer returns nothing
native GetExpiredTimer takes nothing returns timer
native TimerGetRemaining takes timer whichTimer returns real
native CreateTrigger takes nothing returns trigger
native TriggerAddAction takes trigger whichTrigger, code actionFunc returns triggeraction
native TriggerAddCondition takes trigger whichTrigger, boolexpr condition returns nothing
native TriggerRegisterTimerEvent takes trigger whichTrigger, real timeout, boolean periodic returns event
native TriggerRegisterTimerExpireEvent takes trigger t, timer t returns event
native DisableTrigger takes trigger whichTrigger returns nothing
native TriggerSleepAction takes real timeout returns nothing
";

fn world(main: &str, seconds: f64) -> State {
    let src = format!(
        "globals
    integer udg_n = 0
    integer udg_ids = 0
    real udg_r = 0.0
    timer udg_t = null
    trigger udg_trg = null
endglobals
function Count takes nothing returns nothing
    set udg_n = udg_n + 1
    set udg_ids = udg_ids * 10 + GetUnitTypeId(GetEnumUnit())
endfunction
function Footmen takes nothing returns boolean
    return GetUnitTypeId(GetFilterUnit()) != 9
endfunction
function config takes nothing returns nothing
endfunction
function main takes nothing returns nothing
{main}
endfunction
"
    );
    let s = state(WORLD.as_bytes(), b"", src.as_bytes(), seconds).unwrap();
    assert!(s.problems.is_empty(), "{:?}", s.problems);
    s
}

const UNITS: [&str; 4] = [
    "    call CreateUnit(Player(0), 1, 100.0, 0.0, 0.0)",
    "    call CreateUnit(Player(0), 2, 300.0, 0.0, 0.0)",
    "    call CreateUnit(Player(1), 3, 200.0, 0.0, 0.0)",
    "    call CreateUnit(Player(0), 9, 50.0, 0.0, 0.0)",
];

#[test]
fn enumerations_find_units_by_owner_place_and_filter_in_the_places_order() {
    let enumerate = |how: &str| {
        let mut main = UNITS.join("\n");
        main += &format!("\n    local group g = CreateGroup()\n    call {how}\n    call ForGroup(g, function Count)");
        // `local` first: moved to the top.
        let (locals, rest): (Vec<&str>, Vec<&str>) = main.lines().partition(|l| l.trim_start().starts_with("local"));
        world(&(locals.join("\n") + "\n" + &rest.join("\n")), 0.0).globals["udg_ids"].clone()
    };
    // By x: 50 (9), 100 (1), 300 (2); player 1's not.
    assert_eq!(enumerate("GroupEnumUnitsOfPlayer(g, Player(0), null)"), "912");
    assert_eq!(enumerate("GroupEnumUnitsOfPlayer(g, Player(0), Filter(function Footmen))"), "12");
    assert_eq!(enumerate("GroupEnumUnitsInRect(g, Rect(90.0, -1.0, 250.0, 1.0), null)"), "13");
    // 190 to 310: x 200 (3), 300 (2).
    assert_eq!(enumerate("GroupEnumUnitsInRange(g, 250.0, 0.0, 60.0, null)"), "32");
    // The order is the places', not the making's.
    let mut backwards = UNITS.to_vec();
    backwards.reverse();
    let main = format!("    local group g = CreateGroup()\n{}\n    call GroupEnumUnitsOfPlayer(g, Player(0), null)\n    call ForGroup(g, function Count)", backwards.join("\n"));
    assert_eq!(world(&main, 0.0).globals["udg_ids"], "912");
}

#[test]
fn destructables_in_a_rect() {
    let src = "function Kill takes nothing returns nothing
    call KillDestructable(GetEnumDestructable())
endfunction
function config takes nothing returns nothing
endfunction
function main takes nothing returns nothing
    call CreateDestructable(1, 0.0, 0.0, 0.0, 1.0, 0)
    call CreateDestructable(2, 500.0, 0.0, 0.0, 1.0, 0)
    call EnumDestructablesInRect(Rect(-10.0, -10.0, 10.0, 10.0), null, function Kill)
endfunction
";
    let s = state(WORLD.as_bytes(), b"", src.as_bytes(), 0.0).unwrap();
    assert_eq!(s.objects["CreateDestructable(1, 0.0, 0.0, 0.0, 1.0, 0)"], ["KillDestructable(CreateDestructable(1, 0.0, 0.0, 0.0, 1.0, 0))"]);
    assert!(s.objects["CreateDestructable(2, 500.0, 0.0, 0.0, 1.0, 0)"].is_empty());
}

#[test]
fn timers_and_timer_events_run_in_the_games_time() {
    let src = "globals
    integer udg_n = 0
    integer udg_e = 0
    real udg_r = 0.0
    timer udg_t = null
endglobals
function Tick takes nothing returns nothing
    set udg_n = udg_n + 1
    if udg_n == 3 then
        call PauseTimer(GetExpiredTimer())
    endif
endfunction
function Every takes nothing returns nothing
    set udg_e = udg_e + 1
endfunction
function Later takes nothing returns nothing
    call TriggerSleepAction(2.0)
    set udg_r = TimerGetRemaining(udg_t)
endfunction
function config takes nothing returns nothing
endfunction
function main takes nothing returns nothing
    local trigger t = CreateTrigger()
    local trigger w = CreateTrigger()
    set udg_t = CreateTimer()
    call TimerStart(udg_t, 0.5, true, function Tick)
    call TriggerRegisterTimerEvent(t, 1.0, true)
    call TriggerAddAction(t, function Every)
    call TriggerRegisterTimerEvent(w, 0.0, false)
    call TriggerAddAction(w, function Later)
endfunction
";
    let run = |s: f64| state(WORLD.as_bytes(), b"", src.as_bytes(), s).unwrap();
    let s = run(0.0);
    assert_eq!((s.globals["udg_n"].as_str(), s.globals["udg_e"].as_str()), ("0", "0"));
    let s = run(4.25);
    assert!(s.problems.is_empty(), "{:?}", s.problems);
    // Paused after its third expiry; the periodic event at 1, 2, 3, 4.
    assert_eq!(s.globals["udg_n"], "3");
    assert_eq!(s.globals["udg_e"], "4");
    // Paused at 1.5 in its function, already started again: a whole
    // period left.
    assert_eq!(s.globals["udg_r"], "0.5");
}

const EVENTS: &str = "
type agent extends handle
type player extends agent
type widget extends agent
type unit extends widget
type destructable extends widget
type region extends agent
type rect extends agent
type boolexpr extends agent
type filterfunc extends boolexpr
type trigger extends agent
type triggeraction extends handle
type event extends agent
type eventid extends handle
type playerunitevent extends eventid
type unitevent extends eventid
type gamestate extends handle
type unitstate extends handle
globals
    constant playerunitevent EVENT_PLAYER_UNIT_DEATH = ConvertPlayerUnitEvent(20)
    constant unitevent EVENT_UNIT_DEATH = ConvertUnitEvent(53)
    constant unitstate UNIT_STATE_LIFE = ConvertUnitState(0)
endglobals
native ConvertPlayerUnitEvent takes integer i returns playerunitevent
native ConvertUnitEvent takes integer i returns unitevent
native ConvertUnitState takes integer i returns unitstate
native Player takes integer number returns player
native CreateUnit takes player id, integer unitid, real x, real y, real face returns unit
native KillUnit takes unit u returns nothing
native SetUnitState takes unit u, unitstate s, real v returns nothing
native SetUnitPosition takes unit u, real x, real y returns nothing
native GetUnitTypeId takes unit u returns integer
native GetPlayerId takes player p returns integer
native CreateDestructable takes integer objectid, real x, real y, real face, real scale, integer variation returns destructable
native KillDestructable takes destructable d returns nothing
native GetDestructableTypeId takes destructable d returns integer
native Filter takes code func returns filterfunc
native GetFilterUnit takes nothing returns unit
native Rect takes real minx, real miny, real maxx, real maxy returns rect
native CreateRegion takes nothing returns region
native RegionAddRect takes region whichRegion, rect r returns nothing
native IsUnitInRegion takes region whichRegion, unit whichUnit returns boolean
native CreateTrigger takes nothing returns trigger
native TriggerAddAction takes trigger whichTrigger, code actionFunc returns triggeraction
native TriggerRegisterUnitEvent takes trigger whichTrigger, unit whichUnit, unitevent whichEvent returns event
native TriggerRegisterPlayerUnitEvent takes trigger whichTrigger, player whichPlayer, playerunitevent whichPlayerUnitEvent, boolexpr filter returns event
native TriggerRegisterDeathEvent takes trigger whichTrigger, widget whichWidget returns event
native TriggerRegisterEnterRegion takes trigger whichTrigger, region whichRegion, boolexpr filter returns event
native TriggerRegisterLeaveRegion takes trigger whichTrigger, region whichRegion, boolexpr filter returns event
native GetTriggerUnit takes nothing returns unit
native GetDyingUnit takes nothing returns unit
native GetEnteringUnit takes nothing returns unit
native GetLeavingUnit takes nothing returns unit
native GetTriggerPlayer takes nothing returns player
native GetTriggerWidget takes nothing returns widget
native GetTriggerDestructable takes nothing returns destructable
native GetTriggeringRegion takes nothing returns region
native GetTriggerEventId takes nothing returns eventid
";

fn events(functions: &str, main: &str) -> State {
    let src = format!(
        "globals
    string udg_log = \"\"
    region udg_area = null
endglobals
{functions}
function config takes nothing returns nothing
endfunction
function main takes nothing returns nothing
{main}
endfunction
"
    );
    let s = state(EVENTS.as_bytes(), b"", src.as_bytes(), 0.0).unwrap();
    assert!(s.problems.is_empty(), "{:?}", s.problems);
    s
}

#[test]
fn deaths_fire_unit_player_and_widget_events() {
    let s = events(
        "function Mine takes nothing returns nothing
    set udg_log = udg_log + \"u\" + I2S(GetUnitTypeId(GetTriggerUnit()))
endfunction
function Any takes nothing returns nothing
    if GetTriggerEventId() == EVENT_PLAYER_UNIT_DEATH then
        set udg_log = udg_log + \"p\" + I2S(GetUnitTypeId(GetDyingUnit())) + \"/\" + I2S(GetPlayerId(GetTriggerPlayer()))
    endif
endfunction
function Tree takes nothing returns nothing
    set udg_log = udg_log + \"d\" + I2S(GetDestructableTypeId(GetTriggerDestructable()))
endfunction
function NotSeven takes nothing returns boolean
    return GetUnitTypeId(GetFilterUnit()) != 7
endfunction
function I2S takes integer i returns string
    if i == 1 then
        return \"1\"
    elseif i == 2 then
        return \"2\"
    elseif i == 3 then
        return \"3\"
    elseif i == 7 then
        return \"7\"
    endif
    return \"0\"
endfunction",
        "    local unit a = CreateUnit(Player(2), 1, 0.0, 0.0, 0.0)
    local unit b = CreateUnit(Player(2), 7, 0.0, 0.0, 0.0)
    local unit c = CreateUnit(Player(3), 2, 0.0, 0.0, 0.0)
    local destructable d = CreateDestructable(3, 0.0, 0.0, 0.0, 1.0, 0)
    local trigger t = CreateTrigger()
    local trigger p = CreateTrigger()
    local trigger w = CreateTrigger()
    call TriggerRegisterUnitEvent(t, a, EVENT_UNIT_DEATH)
    call TriggerAddAction(t, function Mine)
    call TriggerRegisterPlayerUnitEvent(p, Player(2), EVENT_PLAYER_UNIT_DEATH, Filter(function NotSeven))
    call TriggerAddAction(p, function Any)
    call TriggerRegisterDeathEvent(w, d)
    call TriggerAddAction(w, function Tree)
    call KillUnit(a)
    call KillUnit(a)
    call SetUnitState(b, UNIT_STATE_LIFE, 0.0)
    call KillUnit(c)
    call KillDestructable(d)
    set udg_log = udg_log + \".\" + I2S(GetUnitTypeId(GetTriggerUnit()))",
    );
    // a: its own and its owner's (once: dead is dead); b filtered out; c
    // another player's; the tree; no trigger unit outside an event.
    assert_eq!(s.globals["udg_log"], "\"u1p1/2d3.0\"");
}

#[test]
fn units_entering_and_leaving_a_region() {
    let s = events(
        "function In takes nothing returns nothing
    if IsUnitInRegion(GetTriggeringRegion(), GetEnteringUnit()) then
        set udg_log = udg_log + \"+\"
    endif
endfunction
function Out takes nothing returns nothing
    if GetLeavingUnit() != null then
        set udg_log = udg_log + \"-\"
    endif
endfunction",
        "    local trigger i = CreateTrigger()
    local trigger o = CreateTrigger()
    local unit u
    set udg_area = CreateRegion()
    call RegionAddRect(udg_area, Rect(0.0, 0.0, 100.0, 100.0))
    call TriggerRegisterEnterRegion(i, udg_area, null)
    call TriggerAddAction(i, function In)
    call TriggerRegisterLeaveRegion(o, udg_area, null)
    call TriggerAddAction(o, function Out)
    set u = CreateUnit(Player(0), 1, 50.0, 50.0, 0.0)
    call CreateUnit(Player(0), 1, 500.0, 50.0, 0.0)
    call SetUnitPosition(u, 60.0, 60.0)
    call SetUnitPosition(u, 200.0, 60.0)
    call SetUnitPosition(u, 20.0, 20.0)",
    );
    // Made inside: entered; moved inside: nothing; out: left; back: entered.
    assert_eq!(s.globals["udg_log"], "\"+-+\"");
}

const TABLES: &str = "
type agent extends handle
type unit extends agent
type player extends agent
type hashtable extends agent
native Player takes integer number returns player
native CreateUnit takes player id, integer unitid, real x, real y, real face returns unit
native InitHashtable takes nothing returns hashtable
native StringHash takes string s returns integer
native I2S takes integer i returns string
native SaveInteger takes hashtable table, integer parentKey, integer childKey, integer value returns nothing
native SaveReal takes hashtable table, integer parentKey, integer childKey, real value returns nothing
native SaveUnitHandle takes hashtable table, integer parentKey, integer childKey, unit whichUnit returns boolean
native LoadInteger takes hashtable table, integer parentKey, integer childKey returns integer
native LoadReal takes hashtable table, integer parentKey, integer childKey returns real
native LoadUnitHandle takes hashtable table, integer parentKey, integer childKey returns unit
native HaveSavedInteger takes hashtable table, integer parentKey, integer childKey returns boolean
native RemoveSavedInteger takes hashtable table, integer parentKey, integer childKey returns nothing
native FlushChildHashtable takes hashtable table, integer parentKey returns nothing
";

/// StringHash is the game's (SStrHash2, case and slashes made one), and a
/// hashtable keeps what's saved: by key and kind, removed and flushed.
#[test]
fn string_hash_and_hashtables() {
    let src = r#"globals
    hashtable h = null
    integer array n
    real r = 0.0
    boolean b = false
    unit u = null
endglobals
function config takes nothing returns nothing
endfunction
function main takes nothing returns nothing
    local integer i = 0
    set h = InitHashtable()
    set n[0] = StringHash("hello")
    set n[1] = StringHash("Units/Human")
    set n[2] = StringHash("UNITS\\HUMAN")
    set n[3] = StringHash("")
    loop
        exitwhen i == 3
        call SaveInteger(h, StringHash("customUI|" + I2S(i)), 0, 10 + i)
        set i = i + 1
    endloop
    set n[4] = LoadInteger(h, StringHash("customUI|1"), 0)
    set n[5] = LoadInteger(h, StringHash("customUI|2"), 0)
    call SaveReal(h, 7, 7, 1.5)
    set n[6] = LoadInteger(h, 7, 7)
    set r = LoadReal(h, 7, 7)
    call SaveUnitHandle(h, 1, 2, CreateUnit(Player(0), 1, 0.0, 0.0, 0.0))
    set u = LoadUnitHandle(h, 1, 2)
    call RemoveSavedInteger(h, StringHash("customUI|1"), 0)
    set b = HaveSavedInteger(h, StringHash("customUI|1"), 0) or not HaveSavedInteger(h, StringHash("customUI|0"), 0)
    call FlushChildHashtable(h, StringHash("customUI|2"))
    set n[7] = LoadInteger(h, StringHash("customUI|2"), 0)
endfunction
"#;
    let s = state(TABLES.as_bytes(), b"", src.as_bytes(), 0.0).unwrap();
    assert!(s.problems.is_empty(), "{:?}", s.problems);
    let g = |k: &str| s.globals.get(k).cloned().unwrap_or_default();
    assert_eq!(g("n[0]"), "-1801350911");
    assert_eq!(g("n[1]"), g("n[2]"));
    assert!(!s.globals.contains_key("n[3]") || g("n[3]") == "0");
    assert_eq!((g("n[4]"), g("n[5]")), ("11".into(), "12".into()));
    // An integer and a real under one key are apart.
    assert!(!s.globals.contains_key("n[6]") || g("n[6]") == "0");
    assert_eq!(g("r"), "1.5");
    assert_ne!(g("u"), "null");
    assert_eq!(g("b"), "false");
    assert!(!s.globals.contains_key("n[7]") || g("n[7]") == "0");
}

/// One map built twice: names private to a library written otherwise
/// (`Lib__x`, `Lib_x`), a build's machinery of its own, a trigger more
/// made first. Compared, only that trigger (and its action) differs.
#[test]
fn a_comparison_pairs_renames_and_objects_made_alike_and_leaves_machinery_out() {
    let src = |p: &str, extra: &str, machinery: &str| {
        format!(
            "globals
    integer {p}count = 0
    trigger array {p}ts
    {machinery}
endglobals
function {p}act takes nothing returns nothing
    set {p}count = {p}count + 1
endfunction
function {p}make takes integer i returns nothing
    set {p}ts[i] = CreateTrigger()
    call TriggerAddAction({p}ts[i], function {p}act)
endfunction
function config takes nothing returns nothing
endfunction
function main takes nothing returns nothing
{extra}
    call {p}make(0)
    call {p}make(1)
    call TriggerAddAction(CreateTrigger(), function {p}act)
    call TriggerAddAction(CreateTrigger(), function {p}act)
    call TriggerExecute({p}ts[1])
    call ExecuteFunc(\"{p}act\")
endfunction
"
        )
    };
    let common = format!("{COMMON}native ExecuteFunc takes string funcName returns nothing\n");
    let a = src("Lib__", "", "integer st__x = 1");
    let b = src("Lib_", "    call TriggerAddAction(CreateTrigger(), function config)", "integer wcb__y = 2");
    let map = renames(&a, &b).unwrap();
    assert_eq!(map.get("Lib_count").map(String::as_str), Some("Lib__count"), "{map:?}");
    assert_eq!(map.get("Lib_act").map(String::as_str), Some("Lib__act"), "{map:?}");
    assert_eq!(map.get("Lib_make").map(String::as_str), Some("Lib__make"), "{map:?}");
    let run = |s: &str| state(common.as_bytes(), b"", s.as_bytes(), 0.0).unwrap();
    let (x, y) = (run(&a), run(&b).renamed(&map));
    assert_eq!(x.globals["Lib__count"], "2");
    let c = compare(&x, &y, false, &Families::default());
    assert!(c.only_here.is_empty() && c.other_calls.is_empty() && c.world.is_empty() && c.globals.is_empty(), "{:?} {:?} {:?}", c.only_here, c.other_calls, c.globals);
    // The trigger, and the action it was given.
    assert_eq!(c.only_there.len(), 2, "{:?}", c.only_there);
    assert!(c.only_there.iter().any(|n| y.objects[n].iter().any(|l| l.contains("function config"))), "{:?}", c.only_there);
    // The machinery kept: its globals differ.
    let c = compare(&x, &y, true, &Families::default());
    assert_eq!(c.globals.iter().map(|g| g.0.as_str()).collect::<Vec<_>>(), ["st__x", "wcb__y"]);
    // Without renames, the names are all that differs.
    assert!(!compare(&x, &run(&b), false, &Families::default()).globals.is_empty());
}

/// Names outside strings, a string that's a name whole; any text kept.
#[test]
fn renamed_text_keeps_strings() {
    let map: HashMap<String, String> = [("Lib_a".to_string(), "Lib__a".to_string())].into();
    assert_eq!(renamed("f(Lib_a, \"Lib_a\", \"Lib_a и \\\"ё\\\"\", Lib_ab)", &map), "f(Lib__a, \"Lib__a\", \"Lib_a и \\\"ё\\\"\", Lib_ab)");
}

/// Functions of one tree, many alike: paired by their names but for
/// underscores, and their trees' names with them.
#[test]
fn functions_alike_pair_by_names_but_for_underscores() {
    let src = |p: &str| {
        let mut s = String::from("globals\n");
        for n in ["A", "B", "C"] {
            s += &format!("    integer {n}{p}ID = 0\n");
        }
        s += "endglobals\n";
        for n in ["A", "B", "C"] {
            s += &format!("function {n}{p}cond takes nothing returns boolean\n    return {n}{p}ID == 1\nendfunction\n");
        }
        s
    };
    let map = renames(&src("___"), &src("_")).unwrap();
    for n in ["A", "B", "C"] {
        assert_eq!(map.get(&format!("{n}_cond")), Some(&format!("{n}___cond")), "{map:?}");
        assert_eq!(map.get(&format!("{n}_ID")), Some(&format!("{n}___ID")), "{map:?}");
    }
}

/// Myers' pairs: what's alike in order; nothing for nothing.
#[test]
fn align_pairs_in_order() {
    let none: [u8; 0] = [];
    assert_eq!(align(&none, &none), []);
    assert_eq!(align(&[1], &none), []);
    assert_eq!(align(&[1, 2, 3, 4], &[1, 3, 4, 5]), [(0, 0), (2, 1), (3, 2)]);
}

/// Instances as JassHelper's builds keep them (`si__R_I`, `si__R_V` -1 a
/// live one): one point made first there renumbers all, yet compared
/// only it differs; a holder's field holding a point is said by the
/// pairing, and an array member's isn't an instance's own field.
#[test]
fn instances_renumbered_by_one_made_more_are_a_shift() {
    let src = |extra: bool| {
        let mut s = String::from(
            "globals
    integer si__P_I = 0
    integer si__P_F = 0
    integer array si__P_V
    real array s__P_x
    integer si__H_I = 0
    integer si__H_F = 0
    integer array si__H_V
    integer array s__H_p
    string array s__H_name
    integer array s__H_list
endglobals
function s__P_deallocate takes integer this returns nothing
    set si__P_V[this] = si__P_F
endfunction
function s__H_deallocate takes integer this returns nothing
    set si__H_V[this] = si__H_F
endfunction
function P takes real x returns integer
    set si__P_I = si__P_I + 1
    set si__P_V[si__P_I] = -1
    set s__P_x[si__P_I] = x
    return si__P_I
endfunction
function H takes string n, integer p returns nothing
    set si__H_I = si__H_I + 1
    set si__H_V[si__H_I] = -1
    set s__H_name[si__H_I] = n
    set s__H_p[si__H_I] = p
    set s__H_list[si__H_I * 3 + 1] = 7
endfunction
function config takes nothing returns nothing
endfunction
function main takes nothing returns nothing
",
        );
        if extra {
            s += "    call P(9.0)\n";
        }
        for (n, x) in [("a", "1.0"), ("b", "2.0"), ("c", "3.0")] {
            s += &format!("    call H(\"{n}\", P({x}))\n");
        }
        s + "endfunction\n"
    };
    let (a, b) = (src(false), src(true));
    let run = |s: &str| state(COMMON.as_bytes(), b"", s.as_bytes(), 0.0).unwrap();
    let fam = families(&[&a, &b]);
    assert_eq!(fam.roots.get("P").map(String::as_str), Some("P"));
    assert!(fam.array_members.contains("s__H_list"), "{:?}", fam.array_members);
    let c = compare(&run(&a), &run(&b), false, &fam);
    assert!(c.globals.is_empty(), "{:?}", c.globals);
    let p = c.instances.iter().find(|x| x.root == "P").unwrap();
    assert_eq!((p.here, p.there, p.renumbered), (3, 4, 3));
    assert!(p.only_here.is_empty());
    assert_eq!(p.only_there, ["P[1] P_x=9.0"]);
    assert!(!c.instances.iter().any(|x| x.root == "H"), "{:?}", c.instances);
}

const PLAYERS: &str = "
type agent extends handle
type player extends agent
type playerslotstate extends handle
type mapcontrol extends handle
constant native Player takes integer number returns player
constant native GetLocalPlayer takes nothing returns player
constant native GetPlayerId takes player whichPlayer returns integer
constant native ConvertPlayerSlotState takes integer i returns playerslotstate
constant native ConvertMapControl takes integer i returns mapcontrol
constant native GetPlayerSlotState takes player whichPlayer returns playerslotstate
constant native GetPlayerController takes player whichPlayer returns mapcontrol
constant native GetPlayerName takes player whichPlayer returns string
globals
    constant playerslotstate PLAYER_SLOT_STATE_EMPTY = ConvertPlayerSlotState(0)
    constant playerslotstate PLAYER_SLOT_STATE_PLAYING = ConvertPlayerSlotState(1)
    constant mapcontrol MAP_CONTROL_USER = ConvertMapControl(0)
    constant mapcontrol MAP_CONTROL_COMPUTER = ConvertMapControl(1)
endglobals
";

/// The players given play: their slots, controllers and names; the local
/// player the first user; the rest empty.
#[test]
fn players_in_the_game() {
    let src = "globals
    string udg_seen = \"\"
    integer udg_local = -1
endglobals
function config takes nothing returns nothing
endfunction
function main takes nothing returns nothing
    local integer i = 0
    loop
        exitwhen i > 3
        if GetPlayerSlotState(Player(i)) == PLAYER_SLOT_STATE_PLAYING then
            if GetPlayerController(Player(i)) == MAP_CONTROL_COMPUTER then
                set udg_seen = udg_seen + \"c\"
            endif
            set udg_seen = udg_seen + GetPlayerName(Player(i)) + \";\"
        endif
        set i = i + 1
    endloop
    set udg_local = GetPlayerId(GetLocalPlayer())
endfunction
";
    let run = |seats: &[Seat]| state_with(PLAYERS.as_bytes(), b"", src.as_bytes(), &Game { seats: seats.to_vec(), ..Default::default() }).unwrap();
    let none = run(&[]);
    assert_eq!(none.globals["udg_seen"], "\"\"");
    assert_eq!(none.globals["udg_local"], "0");
    let s = run(&[Seat { id: 3, name: "bot".into(), computer: true }, Seat::user(1)]);
    assert!(s.problems.is_empty(), "{:?}", s.problems);
    assert_eq!(s.globals["udg_seen"], "\"Player 2;cbot;\"");
    assert_eq!(s.globals["udg_local"], "1");
}

/// Players' messages fire the chat events they match: exact or a part,
/// the case ignored, "" any; the event's strings and player.
#[test]
fn chat_fires_its_events() {
    let common = format!("{PLAYERS}
type event extends agent
type trigger extends agent
type triggeraction extends handle
type playerevent extends handle
native CreateTrigger takes nothing returns trigger
native TriggerAddAction takes trigger whichTrigger, code actionFunc returns triggeraction
native TriggerRegisterPlayerChatEvent takes trigger whichTrigger, player whichPlayer, string chatMessageToDetect, boolean exactMatchOnly returns event
constant native GetEventPlayerChatString takes nothing returns string
constant native GetEventPlayerChatStringMatched takes nothing returns string
constant native GetTriggerPlayer takes nothing returns player
native I2S takes integer i returns string
");
    let src = "globals
    string udg_log = \"\"
endglobals
function Said takes nothing returns nothing
    set udg_log = udg_log + I2S(GetPlayerId(GetTriggerPlayer())) + \":\" + GetEventPlayerChatStringMatched() + \"=\" + GetEventPlayerChatString() + \";\"
endfunction
function config takes nothing returns nothing
endfunction
function main takes nothing returns nothing
    local trigger t = CreateTrigger()
    call TriggerRegisterPlayerChatEvent(t, Player(0), \"-ap\", true)
    call TriggerRegisterPlayerChatEvent(t, Player(1), \"go\", false)
    call TriggerAddAction(t, function Said)
    set t = CreateTrigger()
    call TriggerRegisterPlayerChatEvent(t, Player(1), \"\", false)
    call TriggerAddAction(t, function Said)
endfunction
";
    let said = |at: f64, player: i32, text: &str| Said { at, player, text: text.into() };
    let game = Game {
        seconds: 5.0,
        seats: vec![Seat::user(0), Seat::user(1)],
        chat: vec![said(1.0, 0, "-AP"), said(1.0, 0, "-ap now"), said(2.0, 1, "let's GO"), said(9.0, 1, "late")],
        ..Default::default()
    };
    let s = state_with(common.as_bytes(), b"", src.as_bytes(), &game).unwrap();
    assert!(s.problems.is_empty(), "{:?}", s.problems);
    assert_eq!(s.globals["udg_log"], "\"0:-ap=-AP;1:go=let's GO;1:=let's GO;\"");
}

/// A spell cast: its events in their order, what they give, the caster by
/// its global or its type, the enemies around the target.
#[test]
fn a_spell_fires_its_events() {
    let common = format!("{WORLD}
type unitevent extends handle
type playerunitevent extends handle
type alliancetype extends handle
constant native ConvertUnitEvent takes integer i returns unitevent
constant native ConvertPlayerUnitEvent takes integer i returns playerunitevent
constant native ConvertAllianceType takes integer i returns alliancetype
native TriggerRegisterUnitEvent takes trigger whichTrigger, unit whichUnit, unitevent whichEvent returns event
native TriggerRegisterPlayerUnitEvent takes trigger whichTrigger, player whichPlayer, playerunitevent whichPlayerUnitEvent, boolexpr filter returns event
native SetPlayerAlliance takes player sourcePlayer, player otherPlayer, alliancetype whichAllianceSetting, boolean value returns nothing
constant native GetTriggerUnit takes nothing returns unit
constant native GetSpellAbilityId takes nothing returns integer
constant native GetSpellTargetUnit takes nothing returns unit
constant native GetSpellTargetX takes nothing returns real
native GetUnitAbilityLevel takes unit whichUnit, integer abilcode returns integer
constant native IsUnitEnemy takes unit whichUnit, player whichPlayer returns boolean
native I2S takes integer i returns string
native R2S takes real r returns string
");
    let src = "globals
    string udg_log = \"\"
    unit udg_hero = null
    unit array udg_foe
endglobals
function Enemy takes nothing returns boolean
    return IsUnitEnemy(GetFilterUnit(), Player(0))
endfunction
function Count takes nothing returns nothing
    set udg_log = udg_log + \"e\"
endfunction
function Channel takes nothing returns nothing
    set udg_log = udg_log + \"channel;\"
endfunction
function Effect takes nothing returns nothing
    local group g = CreateGroup()
    set udg_log = udg_log + I2S(GetSpellAbilityId()) + \" \" + I2S(GetUnitAbilityLevel(GetTriggerUnit(), GetSpellAbilityId())) + \" \" + R2S(GetSpellTargetX()) + \" \"
    if GetSpellTargetUnit() == udg_foe[2] then
        set udg_log = udg_log + \"foe \"
    endif
    call GroupEnumUnitsInRange(g, 0, 0, 5000, Filter(function Enemy))
    call ForGroup(g, function Count)
    set udg_log = udg_log + \";\"
endfunction
function config takes nothing returns nothing
    call SetPlayerAlliance(Player(2), Player(0), ConvertAllianceType(0), true)
endfunction
function main takes nothing returns nothing
    local trigger t = CreateTrigger()
    set udg_hero = CreateUnit(Player(0), 'Hpal', 0, 0, 0)
    call CreateUnit(Player(2), 'hfoo', 50, 0, 0)
    call CreateUnit(Player(12), 'hfoo', 60, 0, 0)
    set udg_foe[2] = CreateUnit(Player(1), 'hfoo', 100, 0, 0)
    call TriggerRegisterPlayerUnitEvent(t, Player(0), ConvertPlayerUnitEvent(274), null)
    call TriggerAddAction(t, function Effect)
    set t = CreateTrigger()
    call TriggerRegisterUnitEvent(t, udg_hero, ConvertUnitEvent(289))
    call TriggerAddAction(t, function Channel)
endfunction
";
    let spell = |at: f64, unit: &str| crate::Spell { at, unit: unit.into(), ability: 7, level: None, target: None, point: None };
    let game = Game {
        seconds: 5.0,
        spells: vec![
            crate::Spell { point: Some((30.0, 0.0)), level: Some(3), ..spell(1.0, "udg_hero") },
            crate::Spell { target: Some("udg_foe[2]".into()), ..spell(2.0, "Hpal") },
            spell(3.0, "Hamg"),
        ],
        ..Default::default()
    };
    let s = state_with(common.as_bytes(), b"", src.as_bytes(), &game).unwrap();
    assert_eq!(s.problems, ["a spell at 3 s: no unit Hamg"]);
    assert_eq!(s.globals["udg_log"], "\"channel;7 3 30.000 ee;channel;7 3 0.000 foe ee;\"");
}

/// A host that runs natives as the virtual one and tells a recorder each
/// call: what a host with the game does.
struct Told {
    host: crate::host::Virtual,
    recorder: Recorder,
}

impl jass_vm::vm::Host for Told {
    fn native(&mut self, vm: &jass_vm::vm::Vm, n: u32, args: Vec<jass_vm::vm::Value>) -> Result<jass_vm::vm::Value, jass_vm::vm::Stop> {
        let v = self.host.native(vm, n, args.clone())?;
        let native = &vm.program.natives[n as usize];
        self.recorder.native(vm, &native.name, native.returns, &args, &v);
        Ok(v)
    }
    fn execute(&mut self, vm: &jass_vm::vm::Vm, f: u32) -> Result<(), jass_vm::vm::Stop> {
        self.recorder.execute(vm, f);
        self.host.execute(vm, f)
    }
    fn handle(&mut self, id: u32, hold: bool) {
        self.host.handle(id, hold)
    }
}

/// Told each call, a recorder leaves the state the virtual host does: the
/// same objects, names, calls and globals.
#[test]
fn a_recorder_leaves_the_virtual_hosts_state() {
    let src = "globals
    trigger gg_trg_T = null
    unit udg_u = null
    group udg_g = null
endglobals
function config takes nothing returns nothing
endfunction
function main takes nothing returns nothing
    set gg_trg_T = CreateTrigger()
    call TriggerRegisterTimerEvent(gg_trg_T, 2.0, false)
    set udg_u = CreateUnit(Player(1), 1213484355, 10.0, 20.0, 90.0)
    call SetUnitColor(udg_u, ConvertPlayerColor(3))
    set udg_g = CreateGroup()
    call GroupAddUnit(udg_g, udg_u)
    call SetCameraBounds(1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0)
endfunction
";
    let common = format!("{WORLD}
type playercolor extends handle
native ConvertPlayerColor takes integer i returns playercolor
native SetUnitColor takes unit whichUnit, playercolor whichColor returns nothing
native GroupAddUnit takes group whichGroup, unit whichUnit returns nothing
native SetCameraBounds takes real x1, real y1, real x2, real y2, real x3, real y3, real x4, real y4 returns nothing
");
    let program = wc3_build::bytecode::strict(&[("common.j", common.as_bytes()), ("war3map.j", src.as_bytes())]).unwrap();
    let vm = jass_vm::vm::Vm::new(std::rc::Rc::new(program), jass_vm::vm::IEEE);
    let mut told = Told { host: Default::default(), recorder: Recorder::default() };
    for f in [vm.program.init, vm.program.function("main").unwrap()] {
        let mut t = vm.thread(f, Vec::new(), &mut told);
        vm.run(&mut t, &mut told, 1_000_000);
    }
    let recorded = told.recorder.state(&vm);
    let virtual_ = state(common.as_bytes(), b"", src.as_bytes(), 0.0).unwrap();
    assert_eq!(recorded.objects, virtual_.objects);
    assert_eq!(recorded.world, virtual_.world);
    assert_eq!(recorded.globals, virtual_.globals);
    let back = State::from_json(&recorded.to_json()).unwrap();
    assert_eq!((back.objects, back.world, back.globals), (recorded.objects, recorded.world, recorded.globals));
}

/// A host as the game is: `Convert*(n)` gives `n` itself, a handle made a
/// new number; each call told the recorder.
#[derive(Default)]
struct GameLike {
    next: u32,
    recorder: Recorder,
}

impl jass_vm::vm::Host for GameLike {
    fn native(&mut self, vm: &jass_vm::vm::Vm, n: u32, args: Vec<jass_vm::vm::Value>) -> Result<jass_vm::vm::Value, jass_vm::vm::Stop> {
        use jass_vm::vm::{Ty, Value};
        let native = &vm.program.natives[n as usize];
        let v = match native.returns {
            Ty::Handle if native.name == "Player" => match args.first() {
                Some(Value::Int(i)) => Value::Handle(100 + *i as u32),
                _ => Value::Handle(0),
            },
            Ty::Handle if native.name.starts_with("Convert") => match args.first() {
                Some(Value::Int(i)) => Value::Handle(*i as u32),
                _ => Value::Handle(0),
            },
            Ty::Handle => {
                self.next += 1;
                Value::Handle(1000 + self.next)
            }
            t => t.zero(),
        };
        self.recorder.native(vm, &native.name, native.returns, &args, &v);
        Ok(v)
    }
    fn execute(&mut self, _vm: &jass_vm::vm::Vm, _f: u32) -> Result<(), jass_vm::vm::Stop> {
        Ok(())
    }
    fn handle(&mut self, _id: u32, _hold: bool) {}
}

/// The game's `Convert*` values are their numbers: told apart by their
/// types (an alliance type 3 isn't a player colour 3), 0 one too.
#[test]
fn a_recorder_tells_numbers_of_types_apart() {
    let common = "type agent extends handle
type player extends agent
type widget extends agent
type unit extends widget
type playercolor extends handle
type alliancetype extends handle
native Player takes integer number returns player
native CreateUnit takes player id, integer unitid, real x, real y, real face returns unit
native ConvertPlayerColor takes integer i returns playercolor
native ConvertAllianceType takes integer i returns alliancetype
native SetUnitColor takes unit whichUnit, playercolor whichColor returns nothing
native SetPlayerAlliance takes player sourcePlayer, player otherPlayer, alliancetype whichAllianceSetting, boolean value returns nothing
globals
    constant playercolor PLAYER_COLOR_RED = ConvertPlayerColor(0)
    constant playercolor PLAYER_COLOR_YELLOW = ConvertPlayerColor(3)
    constant alliancetype ALLIANCE_SHARED_XP = ConvertAllianceType(3)
endglobals
";
    let src = "globals
    unit udg_u = null
endglobals
function main takes nothing returns nothing
    set udg_u = CreateUnit(Player(1), 1213484355, 10.0, 20.0, 90.0)
    call SetUnitColor(udg_u, PLAYER_COLOR_YELLOW)
    call SetUnitColor(udg_u, PLAYER_COLOR_RED)
    call SetPlayerAlliance(Player(1), Player(2), ALLIANCE_SHARED_XP, true)
endfunction
";
    let program = wc3_build::bytecode::strict(&[("common.j", common.as_bytes()), ("war3map.j", src.as_bytes())]).unwrap();
    let vm = jass_vm::vm::Vm::new(std::rc::Rc::new(program), jass_vm::vm::IEEE);
    let mut host = GameLike { recorder: Recorder::new(&[common.as_bytes(), src.as_bytes()]), ..Default::default() };
    for f in [vm.program.init, vm.program.function("main").unwrap()] {
        let mut t = vm.thread(f, Vec::new(), &mut host);
        vm.run(&mut t, &mut host, 1_000_000);
    }
    let s = host.recorder.state(&vm);
    assert_eq!(s.objects["udg_u"], ["SetUnitColor(udg_u, PLAYER_COLOR_YELLOW)", "SetUnitColor(udg_u, PLAYER_COLOR_RED)"]);
    assert_eq!(s.objects["Player(1)"], ["SetPlayerAlliance(Player(1), Player(2), ALLIANCE_SHARED_XP, true)"]);
    assert_eq!(s.globals["PLAYER_COLOR_RED"], "PLAYER_COLOR_RED");
    assert_eq!(s.globals["ALLIANCE_SHARED_XP"], "ALLIANCE_SHARED_XP");
}

/// A number per object: rows of a hashtable by `GetHandleId` apart, null
/// 0; a number written as the object it is, whatever the order made.
#[test]
fn a_handles_number_is_its_own_and_said_as_the_object() {
    let common = format!("{TABLES}native GetHandleId takes handle h returns integer\n");
    let src = |main: &str| format!("globals\n    hashtable h = null\n    unit a = null\n    unit b = null\n    integer id = 0\n    integer none = 1\n    real r = 0.0\nendglobals\nfunction config takes nothing returns nothing\nendfunction\nfunction main takes nothing returns nothing\n    set h = InitHashtable()\n{main}    call SaveReal(h, GetHandleId(a), 0, 1.5)\n    call SaveReal(h, GetHandleId(b), 0, 2.5)\n    set r = LoadReal(h, GetHandleId(a), 0)\n    set id = GetHandleId(b)\n    set none = GetHandleId(null)\nendfunction\n");
    let (a, b) = ("    set a = CreateUnit(Player(0), 1, 0.0, 0.0, 0.0)\n", "    set b = CreateUnit(Player(0), 1, 0.0, 0.0, 0.0)\n");
    let run = |s: String| state(common.as_bytes(), b"", s.as_bytes(), 0.0).unwrap();
    let s = run(src(&format!("{a}{b}")));
    assert!(s.problems.is_empty(), "{:?}", s.problems);
    assert_eq!((s.globals["r"].as_str(), s.globals["id"].as_str(), s.globals["none"].as_str()), ("1.5", "GetHandleId(b)", "0"));
    assert!(s.objects["h"].contains(&"SaveReal(h, GetHandleId(a), 0, 1.5)".to_string()), "{:?}", s.objects["h"]);
    // Made in another order: the same state.
    let other = run(src(&format!("{b}{a}")));
    assert_eq!((s.objects, s.globals), (other.objects, other.globals));
}

/// `UnitAlive`: made, killed, none.
#[test]
fn a_unit_alive_till_its_killed() {
    let common = format!("{TABLES}native KillUnit takes unit whichUnit returns nothing\n");
    let src = "native UnitAlive takes unit id returns boolean\nglobals\n    unit u = null\n    boolean array b\nendglobals\nfunction config takes nothing returns nothing\nendfunction\nfunction main takes nothing returns nothing\n    set b[0] = UnitAlive(u)\n    set u = CreateUnit(Player(0), 1, 0.0, 0.0, 0.0)\n    set b[1] = UnitAlive(u)\n    call KillUnit(u)\n    set b[2] = UnitAlive(u)\nendfunction\n";
    let s = state(common.as_bytes(), b"", src.as_bytes(), 0.0).unwrap();
    assert!(s.problems.is_empty(), "{:?}", s.problems);
    let b = |i: usize| s.globals.get(&format!("b[{i}]")).is_some_and(|v| v == "true");
    assert_eq!((b(0), b(1), b(2)), (false, true, false));
}
