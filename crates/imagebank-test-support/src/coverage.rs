use std::collections::BTreeSet;

use imagebank_core::{BankError, InvalidInput, UnsupportedImage};

use crate::samples::SampleError;

const BANK_VARIANTS: usize = 15;
const INPUT_VARIANTS: usize = 21;
const IMAGE_VARIANTS: usize = 7;

pub(crate) struct Coverage;

impl Coverage {
    pub(crate) fn check(errors: &[BankError]) -> Result<(), SampleError> {
        let banks: BTreeSet<usize> = errors.iter().map(Self::bank_variant).collect();
        let inputs: BTreeSet<usize> = errors.iter().filter_map(Self::input_variant).collect();
        let images: BTreeSet<usize> = errors.iter().filter_map(Self::image_variant).collect();
        Self::complete("BankError", &banks, BANK_VARIANTS)?;
        Self::complete("InvalidInput", &inputs, INPUT_VARIANTS)?;
        Self::complete("UnsupportedImage", &images, IMAGE_VARIANTS)
    }

    fn complete(family: &'static str, seen: &BTreeSet<usize>, variants: usize) -> Result<(), SampleError> {
        if seen.iter().copied().eq(0..variants) {
            Ok(())
        } else {
            Err(SampleError::Uncovered { family })
        }
    }

    fn bank_variant(error: &BankError) -> usize {
        match error {
            BankError::Name(_) => 0,
            BankError::Hash(_) => 1,
            BankError::Image(_) => 2,
            BankError::Input(_) => 3,
            BankError::NotFound(_) => 4,
            BankError::Conflict { .. } => 5,
            BankError::Confusable { .. } => 6,
            BankError::Busy(_) => 7,
            BankError::Held { .. } => 8,
            BankError::Io { .. } => 9,
            BankError::Integrity { .. } => 10,
            BankError::Refused { .. } => 11,
            BankError::Database { .. } => 12,
            BankError::Migration { .. } => 13,
            BankError::Corrupt { .. } => 14,
        }
    }

    fn input_variant(error: &BankError) -> Option<usize> {
        let BankError::Input(input) = error else {
            return None;
        };
        Some(match input {
            InvalidInput::Rating { .. } => 0,
            InvalidInput::RatingText => 1,
            InvalidInput::Status => 2,
            InvalidInput::Limit { .. } => 3,
            InvalidInput::TooManyFilters { .. } => 4,
            InvalidInput::CollectionWithoutProject => 5,
            InvalidInput::NotAnObject { .. } => 6,
            InvalidInput::Cursor => 7,
            InvalidInput::NoName { .. } => 8,
            InvalidInput::ExportTarget { .. } => 9,
            InvalidInput::ExportTargetUnnamed { .. } => 10,
            InvalidInput::TooManyTags { .. } => 11,
            InvalidInput::TooManyTagsOnEntry { .. } => 12,
            InvalidInput::TextTooLong { .. } => 13,
            InvalidInput::OptionsTooDeep { .. } => 14,
            InvalidInput::NoteTooLong { .. } => 15,
            InvalidInput::ScanTooLarge { .. } => 16,
            InvalidInput::NothingToImport { .. } => 17,
            InvalidInput::NotARegularFile { .. } => 18,
            InvalidInput::FileTooLarge { .. } => 19,
            InvalidInput::TwoNotes => 20,
        })
    }

    fn image_variant(error: &BankError) -> Option<usize> {
        let BankError::Image(image) = error else {
            return None;
        };
        Some(match image {
            UnsupportedImage::TooLarge { .. } => 0,
            UnsupportedImage::Format => 1,
            UnsupportedImage::Header => 2,
            UnsupportedImage::Structure { .. } => 3,
            UnsupportedImage::Dimensions(_) => 4,
            UnsupportedImage::ZeroSize { .. } => 5,
            UnsupportedImage::TooManyPixels { .. } => 6,
        })
    }
}
