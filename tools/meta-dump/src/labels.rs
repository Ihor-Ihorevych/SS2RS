//! Declared names of numbered members, for friendlier labels (roadmap T11-002b).
//!
//! The data names many members only by number. The names here are the ones
//! `docs/re/menu-gadget-members.md` and `docs/re/puppet-record-members.md` (section 2) give;
//! nothing is guessed, and the file's own number always stays in the label.

/// `(owning class, member name in the file, declared name)`, sorted.
const NAMES: &[(&str, &str, &str)] = &[
    ("CListColumnInfo", "1", "lci_fWidth"),
    ("CListColumnInfo", "11", "lci_taHorizontal"),
    ("CListColumnInfo", "12", "lci_taVertical"),
    ("CListColumnInfo", "4", "mgl_idValueFont"),
    ("CListColumnInfo", "5", "mgl_taValueAlignment"),
    ("CListColumnInfo", "6", "lci_strCaption"),
    ("CMGRenderModelFoil", "1", "mgmf_vSize"),
    ("CMGRenderModelFoil", "2", "mgmf_colFoil"),
    ("CMGRenderModelOrientation", "1", "mgrmo_fHeading"),
    ("CMGRenderModelOrientation", "2", "mgrmo_fPitch"),
    ("CMGRenderModelOrientation", "3", "mgrmo_fBanking"),
    ("CMenuControllerButton", "1", "mcb_mbtButtonType"),
    ("CMenuControllerButton", "2", "mcb_strText"),
    ("CMenuControllerButton", "3", "mcb_vOffset"),
    ("CMenuControllerButton", "4", "mcb_vSize"),
    ("CMenuControllerButton", "5", "mcb_fStretch"),
    ("CMenuGadgetButtonBarLayout", "2", "mgl_amcbLeftSideButtons"),
    (
        "CMenuGadgetButtonBarLayout",
        "3",
        "mgl_amcbRightSideButtons",
    ),
    ("CMenuGadgetButtonBarLayout", "4", "mgl_fPadding"),
    ("CMenuGadgetChapterListLayout", "1", "mgl_idCaptionFont"),
    ("CMenuGadgetFriendsListLayout", "1", "mgl_idCaptionFont"),
    (
        "CMenuGadgetFriendsListLayout",
        "2",
        "mgl_pmglStatusBarLayout",
    ),
    ("CMenuGadgetImageLayout", "1", "mgl_ptexTexture"),
    ("CMenuGadgetImageLayout", "2", "mgl_bFlipX"),
    ("CMenuGadgetImageLayout", "3", "mgl_bFlipY"),
    ("CMenuGadgetImageSelectBoxLayout", "1", "mgl_astrOptions"),
    ("CMenuGadgetImageSelectBoxLayout", "2", "mg_iDefaultValue"),
    ("CMenuGadgetImageSelectBoxLayout", "3", "mgl_ptexTexture00"),
    ("CMenuGadgetIntegerSelectBoxLayout", "1", "mgl_slMinValue"),
    ("CMenuGadgetIntegerSelectBoxLayout", "2", "mgl_slMaxValue"),
    (
        "CMenuGadgetIntegerSelectBoxLayout",
        "3",
        "mg_slDefaultValue",
    ),
    (
        "CMenuGadgetIntegerSelectBoxLayout",
        "4",
        "mgl_slUpDnIncrement",
    ),
    ("CMenuGadgetLabelLayout", "1", "mgl_bBackground"),
    ("CMenuGadgetLabelLayout", "2", "mgl_colBackgroundColor"),
    ("CMenuGadgetLabelLayout", "3", "mgl_bOutline"),
    ("CMenuGadgetLabelLayout", "4", "mgl_colOutlineColor"),
    ("CMenuGadgetLabelLayout", "5", "mgl_bStrikeThrough"),
    ("CMenuGadgetLabelLayout", "6", "mgl_fStrikeHeight"),
    ("CMenuGadgetLabelLayout", "7", "mgl_colStrikeBegin"),
    ("CMenuGadgetLabelLayout", "8", "mgl_colStrikeEnd"),
    ("CMenuGadgetLayout", "1", "mgl_idName"),
    ("CMenuGadgetLayout", "2", "mgl_vPos"),
    ("CMenuGadgetLayout", "3", "mgl_vSize"),
    ("CMenuGadgetLayout", "4", "mgl_mtxtGadgetText"),
    ("CMenuGadgetLayout", "5", "mgl_colColor"),
    ("CMenuGadgetLayout", "6", "mgl_bHidden"),
    ("CMenuGadgetLayout", "7", "mgl_plaPlatform"),
    ("CMenuGadgetLinkLayout", "1", "mgl_idLink"),
    ("CMenuGadgetListLayout", "1", "mgl_fArrowSize"),
    ("CMenuGadgetListLayout", "10", "mgl_bDrawMargins"),
    ("CMenuGadgetListLayout", "11", "mgl_fRowHeight"),
    ("CMenuGadgetListLayout", "12", "mgl_colRowBackground"),
    ("CMenuGadgetListLayout", "13", "mgl_pmglVerticalSlider"),
    ("CMenuGadgetListLayout", "14", "mgl_idCaptionFont"),
    ("CMenuGadgetListLayout", "2", "mgl_fArrowOffset"),
    ("CMenuGadgetListLayout", "3", "mgl_clciColumnInfos"),
    ("CMenuGadgetListLayout", "7", "mgl_fRowPadding"),
    ("CMenuGadgetListLayout", "9", "mgl_idIndexFont"),
    ("CMenuGadgetOptiMatchListLayout", "1", "mgl_idCaptionFont"),
    ("CMenuGadgetOptiMatchListLayout", "2", "mgl_bShowPing"),
    ("CMenuGadgetOptionSelectBoxLayout", "1", "mgl_astrOptions"),
    ("CMenuGadgetOptionSelectBoxLayout", "2", "mg_iDefaultValue"),
    ("CMenuGadgetProgressBarLayout", "1", "mgl_colBorder"),
    ("CMenuGadgetRenderModelLayout", "1", "mgl_strModelPath"),
    ("CMenuGadgetRenderModelLayout", "2", "mgl_fDistance"),
    ("CMenuGadgetRenderModelLayout", "3", "mgl_moOrientation"),
    ("CMenuGadgetRenderModelLayout", "4", "mgl_bRotation"),
    ("CMenuGadgetRenderModelLayout", "5", "mgl_fFOV"),
    ("CMenuGadgetRenderModelLayout", "6", "mgl_fRotSpeedH"),
    ("CMenuGadgetRenderModelLayout", "7", "mgl_strAnimation"),
    ("CMenuGadgetRenderModelLayout", "8", "mgl_bBackgroundFoil"),
    ("CMenuGadgetRenderModelLayout", "9", "mgl_mfFoil"),
    ("CMenuGadgetScrollListLayout", "3", "mgl_iActiveItem"),
    ("CMenuGadgetScrollListLayout", "4", "mgl_fScrollSpeed"),
    ("CMenuGadgetSelectBoxLayout", "2", "mgl_vBoxSize"),
    ("CMenuGadgetSelectBoxLayout", "3", "mgl_vArrowSize"),
    ("CMenuGadgetSelectBoxLayout", "4", "mgl_vArrowOffset"),
    ("CMenuGadgetSelectBoxLayout", "5", "mgl_idValueFont"),
    ("CMenuGadgetSelectBoxLayout", "7", "mgl_fPadding"),
    ("CMenuGadgetSelectBoxLayout", "8", "mgl_taValueAlignment"),
    ("CMenuGadgetServerListLayout", "1", "mgl_idCaptionFont"),
    ("CMenuGadgetSliderBoxLayout", "1", "mg_ulDefaultValue"),
    ("CMenuGadgetSliderBoxLayout", "2", "mg_ulStep"),
    ("CMenuGadgetSliderBoxLayout", "3", "mg_ctMarkers"),
    ("CMenuGadgetSliderBoxLayout", "4", "mg_fValueMultiplier"),
    ("CMenuGadgetSliderBoxLayout", "5", "mg_fValueAdd"),
    ("CMenuGadgetVerticalSliderLayout", "1", "mgl_vArrowSize"),
    ("CMenuGadgetVerticalSliderLayout", "2", "mgl_vArrowOffset"),
    ("CMenuGadgetVerticalSliderLayout", "3", "mgl_colBackground"),
    ("CMenuScreenLayout", "1", "msl_idName"),
    ("CMenuScreenLayout", "2", "msl_cmglGadgets"),
    ("CMenuScreenLayout", "3", "ms_strUnderlay"),
    ("CMenuScreenLayout", "4", "ms_strOverlay"),
    ("CMenuText", "1", "mtxt_strText"),
    ("CMenuText", "2", "mtxt_idFontTemplate"),
    ("CMenuText", "4", "mtxt_vTextOffset"),
    ("CMenuText", "5", "mtxt_taTextAlignH"),
    ("CMenuText", "6", "mtxt_taTextAlignV"),
    ("CMiscPupeptParams", "8", "mpp_esEnemySize"),
    ("SPuppetBodyParams", "1", "pbp_fStretch"),
    ("SPuppetBodyParams", "10", "pbp_strModel"),
    ("SPuppetBodyParams", "11", "pbp_vViewOriginSitting"),
    ("SPuppetBodyParams", "12", "pbp_qvShootOriginSitting"),
    ("SPuppetBodyParams", "3", "pbp_vViewOrigin"),
    ("SPuppetBodyParams", "4", "pbp_qvShootOrigin"),
    ("SPuppetBodyParams", "6", "pbp_vShootTarget"),
    ("SPuppetBodyParams", "7", "pbp_vViewTarget"),
    ("SPuppetDeathParams", "1", "pdp_bExplodes"),
    ("SPuppetDeathParams", "2", "pdp_fExplosionDamage"),
    ("SPuppetDeathParams", "3", "pdp_fExplosionFallOff"),
    ("SPuppetDeathParams", "4", "pdp_fExplosionHotSpot"),
    ("SPuppetEffectParams", "1", "pfx_ulStepEffectPlatforms"),
    ("SPuppetEffectParams", "2", "pfx_ulStepSoundPlatforms"),
    ("SPuppetEnvironmentParams", "1", "pep_fAcceleration"),
    ("SPuppetEnvironmentParams", "2", "pep_fDecceleration"),
    ("SPuppetEnvironmentParams", "3", "pep_fSpeedMin"),
    ("SPuppetEnvironmentParams", "4", "pep_fSpeedMax"),
    ("SPuppetEnvironmentParams", "5", "pep_fMovingRotationMin"),
    ("SPuppetEnvironmentParams", "6", "pep_fMovingRotationMax"),
    ("SPuppetEnvironmentParams", "7", "pep_fWalkVelocity"),
    ("SPuppetHealthParams", "1", "php_slMaxHealth"),
    ("SPuppetHealthParams", "2", "php_slMaxArmor"),
    ("SPuppetHealthParams", "3", "php_ghFallingHitDamage"),
];

/// The declared name of the member `member` that `class` declares, if a spec gives one.
#[must_use]
pub fn declared_name(class: &str, member: &str) -> Option<&'static str> {
    NAMES
        .binary_search_by(|(c, m, _)| (*c, *m).cmp(&(class, member)))
        .ok()
        .map(|i| NAMES[i].2)
}

/// `Class.member`, with ` (declared name)` after it when a spec gives one.
#[must_use]
pub fn member_label(class: &str, member: &str) -> String {
    match declared_name(class, member) {
        Some(name) => format!("{class}.{member} ({name})"),
        None => format!("{class}.{member}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_members_get_their_declared_name_and_keep_their_number() {
        assert_eq!(
            member_label("SPuppetHealthParams", "1"),
            "SPuppetHealthParams.1 (php_slMaxHealth)"
        );
        assert_eq!(
            member_label("CMenuGadgetLayout", "3"),
            "CMenuGadgetLayout.3 (mgl_vSize)"
        );
        assert_eq!(member_label("CTestItem", "1"), "CTestItem.1");
    }

    #[test]
    fn the_table_is_sorted_so_that_the_search_finds_every_row() {
        assert!(
            NAMES
                .windows(2)
                .all(|w| (w[0].0, w[0].1) < (w[1].0, w[1].1))
        );
        for (class, member, name) in NAMES {
            assert_eq!(declared_name(class, member), Some(*name));
        }
    }
}
