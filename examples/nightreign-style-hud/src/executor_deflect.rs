// Transplantation feat-nr-nightfarers-to-er build.md B80 (user 2026-11-26: "the deflect seems to use GA's default poise;
// better use the original").
//
// NR: an enemy attack that is just-guarded costs the attacker AtkParam_Npc.atkSa_JustGuard poise (12 or 18 on most melee
// rows). ER has no such field, and GA's deflect bonus (SpEffects 102007-102010) only follows its Deflecting Hardtear, so
// the Executor's stance deflect cost the attacker nothing. The HitIns dispatcher hook records the last attack that
// reached the local player (attack row and attacker pointer); when the HKS core marks an Executor just guard (880734,
// 0.1 s, NF_ExecutorDamage), the attacker loses the NR value (nr_justguard_poise.rs) from its poise, written the same way
// the Duchess restage writes posture damage. An enemy owned by another co-op machine is skipped (no native carrier).

const SP_EXECUTOR_JUST_GUARD: i32 = 880734;
const EXECUTOR_DEFLECT_HIT_MAX_AGE: Duration = Duration::from_millis(500);

#[derive(Clone, Copy)]
struct LocalPlayerHit {
    atk_id: i32,
    table: i32,
    source_chr: usize,
    at: Instant,
}

static LAST_LOCAL_PLAYER_HIT: Mutex<Option<LocalPlayerHit>> = Mutex::new(None);

/// HitIns dispatcher (every hit, before the guard is resolved): remember the last attack that reached the local player.
fn note_local_player_hit(source_chr: usize, target_damage_module: usize, damage_data: usize) {
    if source_chr == 0
        || damage_data == 0
        || target_damage_module == 0
        || target_damage_module != LOCAL_DAMAGE_MODULE.load(Ordering::Acquire)
    {
        return;
    }
    // The hook owns this payload only for the duration of this native call.
    let (atk_id, table) = unsafe {
        (
            read_i32(damage_data + UNDERTAKER_DAMAGE_ATK_ID_OFFSET),
            read_i32(damage_data + UNDERTAKER_DAMAGE_ATK_TABLE_OFFSET),
        )
    };
    if let Ok(mut last) = LAST_LOCAL_PLAYER_HIT.try_lock() {
        *last = Some(LocalPlayerHit { atk_id, table, source_chr, at: Instant::now() });
    }
}

/// NR deflect poise of a recorded hit: AtkParam_Npc rows only (table 0), and only while the record is fresh.
fn executor_deflect_poise(hit: &LocalPlayerHit, age: Duration) -> u8 {
    if age > EXECUTOR_DEFLECT_HIT_MAX_AGE || hit.table != 0 {
        return 0;
    }
    crate::nr_justguard_poise::nr_justguard_poise(hit.atk_id)
}

#[derive(Default)]
struct ExecutorDeflectPoise {
    just_guard: bool,
}

impl ExecutorDeflectPoise {
    fn update(&mut self, world_chr_man: &mut WorldChrMan, role: Role) {
        let just = role == Role::Executor
            && world_chr_man
                .main_player
                .as_ref()
                .is_some_and(|player| chr_has_speffect(&player.chr_ins, SP_EXECUTOR_JUST_GUARD));
        let entered = just && !self.just_guard;
        self.just_guard = just;
        if !entered {
            return;
        }
        let Some(hit) = LAST_LOCAL_PLAYER_HIT.lock().ok().and_then(|mut last| last.take()) else {
            log_line("[nightfarer] executor deflect: no recorded hit".to_string());
            return;
        };
        let age = hit.at.elapsed();
        let poise = executor_deflect_poise(&hit, age);
        if poise == 0 {
            log_line(format!(
                "[nightfarer] executor deflect: atk {} table {} age {} ms -> no NR poise damage",
                hit.atk_id,
                hit.table,
                age.as_millis()
            ));
            return;
        }
        let handle = world_chr_man
            .chr_inses_by_distance()
            .iter()
            .find(|entry| entry.chr_ins.as_ptr() as usize == hit.source_chr)
            .map(|entry| unsafe { entry.chr_ins.as_ref() }.field_ins_handle);
        let Some(handle) = handle else {
            log_line(format!("[nightfarer] executor deflect: atk {} attacker not found", hit.atk_id));
            return;
        };
        if world_chr_man.chr_ins_by_handle(&handle).is_some_and(coop_chr_native) {
            log_line(format!("[nightfarer] executor deflect: atk {} on a remote enemy, poise skipped", hit.atk_id));
            return;
        }
        if let Some(enemy) = world_chr_man.chr_ins_by_handle_mut(&handle) {
            let before = enemy.modules.as_ref().super_armor.as_ref().sa_durability;
            apply_duchess_replay_posture_damage(
                enemy,
                DuchessReplayPayload { super_armor_damage: f32::from(poise), ..Default::default() },
            );
            let after = enemy.modules.as_ref().super_armor.as_ref().sa_durability;
            log_line(format!(
                "[nightfarer] executor deflect: atk {} -> attacker poise -{poise} ({before:.1} -> {after:.1})",
                hit.atk_id
            ));
        }
    }
}

#[cfg(test)]
mod executor_deflect_tests {
    use super::*;

    #[test]
    fn b80_justguard_poise_table_is_sorted_and_uses_nr_values() {
        let table = crate::nr_justguard_poise::NR_JUSTGUARD_POISE;
        assert!(table.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(table.iter().all(|r| r.1 > 0));
        assert_eq!(crate::nr_justguard_poise::nr_justguard_poise(101500), 18);
        assert_eq!(crate::nr_justguard_poise::nr_justguard_poise(-1), 0);
    }

    #[test]
    fn b80_deflect_poise_only_for_fresh_npc_hits() {
        let hit = LocalPlayerHit { atk_id: 101500, table: 0, source_chr: 1, at: Instant::now() };
        assert_eq!(executor_deflect_poise(&hit, Duration::from_millis(100)), 18);
        assert_eq!(executor_deflect_poise(&hit, Duration::from_millis(900)), 0);
        assert_eq!(executor_deflect_poise(&LocalPlayerHit { table: 1, ..hit }, Duration::ZERO), 0);
    }
}
