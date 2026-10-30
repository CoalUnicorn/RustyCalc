//! Identity checks are synchronous because event signals can replace a reset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DraftOwner {
    pub workbook: u64,
    pub structure: u64,
    pub sheet: u32,
}

impl DraftOwner {
    pub(crate) fn validate(self, workbook: u64, structure: u64) -> Result<(), String> {
        if self.workbook != workbook || self.structure != structure {
            Err(
                "The workbook structure changed. Discard this draft and choose the rule again."
                    .into(),
            )
        } else {
            Ok(())
        }
    }
    pub(crate) fn can_capture(self, workbook: u64, structure: u64, sheet: u32) -> bool {
        self.validate(workbook, structure).is_ok() && self.sheet == sheet
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reset_or_replacement_invalidates_even_identical_rules() {
        let owner = DraftOwner {
            workbook: 2,
            structure: 7,
            sheet: 0,
        };
        assert!(owner.validate(2, 8).is_err());
        assert!(owner.validate(3, 7).is_err());
        assert!(owner.validate(2, 7).is_ok());
    }
    #[test]
    fn capture_requires_source_sheet_and_model() {
        let owner = DraftOwner {
            workbook: 2,
            structure: 7,
            sheet: 0,
        };
        assert!(owner.can_capture(2, 7, 0));
        assert!(!owner.can_capture(2, 7, 1));
        assert!(!owner.can_capture(3, 7, 0));
        assert!(!owner.can_capture(2, 8, 0));
    }
}
