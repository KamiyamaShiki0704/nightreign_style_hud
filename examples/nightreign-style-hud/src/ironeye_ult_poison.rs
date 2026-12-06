// Transplantation feat-nr-nightfarers-to-er build.md B84/B85: NR charged-ultimate poison (relic 7034600).
//
// NR puts the 300 buildup on the poison arrow; in ER neither that arrow's bullet row nor its attack row ever moved the
// enemy's poison gauge (B83 log), so every enemy that loses HP when the charged ultimate (620000) fires its arrows
// (2.87 s) gets the poison SpEffect 889120005 once. A directly applied status effect fills the normal gauge (as poison
// swamps do), so resistance still decides. Verified in game 2026-11-29 (user).

const IRONEYE_ULT_CHARGED_ANIM: i32 = 620000;
/// Charged-ultimate poison (NR 7034602, 300 buildup) as ported.
const IRONEYE_SP_ULT_POISON: i32 = 889120005;
/// HP lost in this span of 620000 counts as hit by its arrows (fired at 2.87 s).
const IRONEYE_ULT_FIRE_FROM: f32 = 2.8;
const IRONEYE_ULT_FIRE_UNTIL: f32 = 3.9;
const IRONEYE_ULT_TARGETS: usize = 64;

/// Whether an enemy that had `before` HP just before the arrows has been hit by them now.
fn ironeye_ult_arrow_hit(anim: i32, time: f32, before: i32, hp: i32) -> bool {
    anim.rem_euclid(1_000_000) == IRONEYE_ULT_CHARGED_ANIM
        && (IRONEYE_ULT_FIRE_FROM..=IRONEYE_ULT_FIRE_UNTIL).contains(&time)
        && hp > 0
        && hp < before
}

struct IroneyeUltTarget {
    handle: FieldInsHandle,
    hp_before: i32,
}

/// Enemies watched from the start of a charged ultimate until its arrow span ends.
#[derive(Default)]
struct IroneyeUltPoison {
    last_anim: i32,
    targets: Vec<IroneyeUltTarget>,
}

impl IroneyeUltPoison {
    fn update(&mut self, world_chr_man: &mut WorldChrMan, role: Role) {
        if role != Role::Ironeye {
            self.targets.clear();
            return;
        }
        let Some((anim, time)) =
            world_chr_man.main_player.as_ref().map(|player| crate::nightfarer_input::current_anim(player))
        else {
            return;
        };
        let charged = anim.rem_euclid(1_000_000) == IRONEYE_ULT_CHARGED_ANIM;
        let entered = anim != self.last_anim;
        self.last_anim = anim;
        if entered && charged {
            self.targets = world_chr_man
                .chr_inses_by_distance()
                .iter()
                .filter_map(|entry| {
                    let chr = unsafe { entry.chr_ins.as_ref() };
                    if scholar_reject_reason(chr).is_some() {
                        return None;
                    }
                    Some(IroneyeUltTarget {
                        handle: chr.field_ins_handle,
                        hp_before: chr.modules.as_ref().data.as_ref().hp,
                    })
                })
                .take(IRONEYE_ULT_TARGETS)
                .collect();
        }
        if !charged || time > IRONEYE_ULT_FIRE_UNTIL {
            self.targets.clear();
            return;
        }
        self.targets.retain_mut(|target| {
            let Some(enemy) = world_chr_man.chr_ins_by_handle_mut(&target.handle) else {
                return false;
            };
            let hp = enemy.modules.as_ref().data.as_ref().hp;
            if time < IRONEYE_ULT_FIRE_FROM {
                target.hp_before = hp;
                return true;
            }
            if !ironeye_ult_arrow_hit(anim, time, target.hp_before, hp) {
                return true;
            }
            apply_enemy_speffect(enemy, IRONEYE_SP_ULT_POISON);
            log_line(format!(
                "[nightfarer] ironeye charged ultimate hit c{:04}: hp {} -> {hp}, poison buildup applied",
                enemy.character_id, target.hp_before
            ));
            false
        });
    }
}

#[cfg(test)]
mod ironeye_ult_tests {
    use super::*;

    #[test]
    fn b84_arrow_hit_is_hp_lost_while_the_arrows_fire() {
        assert!(ironeye_ult_arrow_hit(620000, 2.9, 1000, 400));
        assert!(ironeye_ult_arrow_hit(902620000, 3.5, 1000, 999));
        assert!(!ironeye_ult_arrow_hit(620005, 2.9, 1000, 400), "the uncharged ultimate does not poison");
        assert!(!ironeye_ult_arrow_hit(620000, 1.0, 1000, 400), "damage before the arrows");
        assert!(!ironeye_ult_arrow_hit(620000, 2.9, 1000, 1000), "not damaged");
        assert!(!ironeye_ult_arrow_hit(620000, 2.9, 1000, 0), "killed");
    }
}
