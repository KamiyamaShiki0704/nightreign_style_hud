// Transplantation feat-nr-nightfarers-to-er build.md B80 (user 2026-11-26: the heroes' relic effects are always on).
//
// NR gives a relic effect through AttachEffectParam.passiveSpEffectId: a near-empty SpEffect whose stateInfo is the gate
// of the effect. Two kinds of gates, both native in ER as well (Saved/.../20261126-relic-effects/):
//   - TAE AttackBehavior/BulletBehavior events with StateInfo (+14): fire only while the player has a SpEffect with
//     that stateInfo (Wylder ultimate fire 2016, Guardian ultimate regen 2046, Ironeye skill poison 2393, Ironeye
//     charged-ultimate poison 2258 via the passive's cycle 7034601, Raider ultimate 2113 via cycle 7310001).
//   - SpEffect invocationConditionsStateChange1: a trigger row only takes effect while the owner carries that state
//     (ER rows 800-832 use 322/323 the same way); the trigger rows then run a behavior or give a buff.
// The passive rows (closure-plan-relics.json, NR ids) are kept on the player for the hero's whole session. Where GA's
// own animations carry no NR trigger event, the trigger row is applied here when the animation starts, the way NR's
// animation would (NR c0000 TAE search, same folder): Duchess backstab 31710 -> 7031801 (stealth 7031803 for 10 s);
// Guardian guard animations -> 7033401 (state 2260 while guarding), guard-hit reactions 19450/19460/19470 -> 7033403
// (shockwave behavior 990503070 through 7033404).

const RELIC_SCHOLAR_LINK_DOT: i32 = 7036401;
// B81 (user test 2026-11-27: no stealth after a backstab): NR re-applies 7031801 (state 2038, no duration) every frame of
// the backstab's TAE window and the passive 7031800 checks the state every 0.1 s; one application from here lasted a
// frame and was missed. The passive's own result row 7031802 (0.1 s, then 7031803 stealth for 10 s) is applied instead.
const RELIC_DUCHESS_BACKSTAB: i32 = 7031802;
const RELIC_GUARDIAN_GUARDING: i32 = 7033401;
const RELIC_GUARDIAN_GUARD_HIT: i32 = 7033403;
const RELIC_RECLUSE_TERRA_MAGICA: i32 = 7032801;
/// B81: 7032801 is the 30 s marker (cycle cleared); 7032802 casts Terra Magica (behavior 869050000 at dummy 900).
const RELIC_RECLUSE_TERRA_MAGICA_CAST: i32 = 7032802;
const RELIC_DUCHESS_BACKSTAB_ANIM: i32 = 31710;
const RELIC_GUARDIAN_GUARD_HIT_ANIMS: &[i32] = &[
    19200, 19250, 19300, 19400, 19450, 19480, 19481, 19482, 19490, 19491, 19492, // Small
    19210, 19260, 19310, 19410, 19460, 19483, 19484, 19485, 19493, 19494, 19495, // Middle
    19220, 19270, 19320, 19420, 19470, 19486, 19496, // Large and ExLarge
    19800, 19801, 19802, 19810, 19811, 19812, 19820, 19821, 19822, 19830, 19831, 19832, // JustGuard
];
const RELIC_GUARDIAN_GUARDING_ANIMS: [i32; 10] =
    [160, 20440, 20441, 20442, 20443, 23080, 27200, 27201, 27202, 27203];

/// NR passive SpEffects of the requested relic effects, per hero (NR AttachEffectParam -> passiveSpEffectId).
fn relic_passives(role: Role) -> &'static [i32] {
    match role {
        // 7010500 ultimate spreads fire
        Role::Wylder => &[7010500],
        // 7012000 ultimate heals over time; 7033400/7033402 shockwave on a successful guard; 7011000 longer whirlwind
        // (B81: cycle 7011001 state 2037 gates the skill bullets 6084-6087 of 510000/510005)
        Role::Guardian => &[7012000, 7033400, 7033402, 7011000],
        // 6500200 -> 7500200 skill poison + burst; 7034600 charged ultimate poison; 7280000 weak point 22 s
        Role::Ironeye => &[7500200, 7034600, 7280000],
        // 7031800 hard to spot after a backstab
        Role::Duchess => &[7031800],
        // 7031300 hit during the skill -> attack/stamina; 7310000 ultimate lasts longer
        Role::Raider => &[7031300, 7310000],
        // 7011200 ghostflame explosion; 7031200 ultimate empowers allies
        Role::Revenant => &[7011200, 7031200],
        // 7032800 residue triggers Terra Magica
        Role::Recluse => &[7032800],
        // 7036400 linked enemies take damage; 7036200 progress decays slower (DLL: SCHOLAR_SCAN_DECAY halved)
        Role::Scholar => &[7036400, 7036200],
        Role::Executor | Role::Undertaker => &[],
    }
}

fn remove_relic_outputs(player: &mut eldenring::cs::PlayerIns, role: Role) {
    for &effect in relic_passives(role) {
        player.chr_ins.remove_speffect(effect);
    }
    if role == Role::Guardian {
        player.chr_ins.remove_speffect(RELIC_GUARDIAN_GUARDING);
    }
}

/// Animation-start triggers for relic effects whose NR trigger event is in an animation GA owns.
#[derive(Default)]
struct RelicTriggers {
    last_anim: i32,
}

impl RelicTriggers {
    fn update(&mut self, player: &mut eldenring::cs::PlayerIns, role: Role) {
        let (anim, _) = crate::nightfarer_input::current_anim(player);
        let local = anim.rem_euclid(1_000_000);
        let entered = anim != self.last_anim;
        self.last_anim = anim;
        match role {
            Role::Duchess => {
                if entered && local == RELIC_DUCHESS_BACKSTAB_ANIM {
                    player.apply_speffect(RELIC_DUCHESS_BACKSTAB, true);
                    log_line(format!("[nightfarer] relic: backstab {anim} -> {RELIC_DUCHESS_BACKSTAB} (stealth)"));
                }
            }
            Role::Guardian => {
                if entered && RELIC_GUARDIAN_GUARD_HIT_ANIMS.contains(&local) {
                    player.apply_speffect(RELIC_GUARDIAN_GUARD_HIT, true);
                    log_line(format!("[nightfarer] relic: guard hit {anim} -> {RELIC_GUARDIAN_GUARD_HIT} (shockwave)"));
                }
                set_effect(player, RELIC_GUARDIAN_GUARDING, RELIC_GUARDIAN_GUARDING_ANIMS.contains(&local));
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod relic_tests {
    use super::*;

    #[test]
    fn guardian_shockwave_accepts_guard_hits_and_excludes_guard_breaks() {
        for id in [19200, 19310, 19420, 19450, 19460, 19470, 19496, 19832] {
            assert!(RELIC_GUARDIAN_GUARD_HIT_ANIMS.contains(&id), "{id}");
        }
        for id in [19500, 19510, 19520, 19560, 19561, 19570, 19487, 19488] {
            assert!(!RELIC_GUARDIAN_GUARD_HIT_ANIMS.contains(&id), "{id}");
        }
    }

    #[test]
    fn b80_every_requested_hero_has_its_relic_passives() {
        assert_eq!(relic_passives(Role::Wylder), &[7010500]);
        assert!(relic_passives(Role::Guardian).contains(&7011000));
        assert!(relic_passives(Role::Guardian).contains(&7012000) && relic_passives(Role::Guardian).contains(&7033402));
        assert!(relic_passives(Role::Ironeye).contains(&7500200) && relic_passives(Role::Ironeye).contains(&7280000));
        assert_eq!(relic_passives(Role::Duchess), &[7031800]);
        assert_eq!(relic_passives(Role::Raider), &[7031300, 7310000]);
        assert_eq!(relic_passives(Role::Revenant), &[7011200, 7031200]);
        assert_eq!(relic_passives(Role::Recluse), &[7032800]);
        assert_eq!(relic_passives(Role::Scholar), &[7036400, 7036200]);
        assert!(relic_passives(Role::Executor).is_empty() && relic_passives(Role::Undertaker).is_empty());
    }
}
