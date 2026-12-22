//! Strict paired admission for scripted acquisition only.
use super::{Invalid, UnitScale};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Request {
    pub channel: u8,
    pub min_mv: i32,
    pub max_mv: i32,
    pub divisor: i32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Input {
    pub request: Request,
    pub coarse: usize,
    pub level: usize,
    pub coarse_word: u16,
    pub fine_word: u16,
}

pub(crate) fn resolve(bytes: &[u8], requests: [Request; 2]) -> Result<[Input; 2], Invalid> {
    let scale = UnitScale::decode(bytes)?;
    let input = |index: usize| {
        let request = requests[index];
        if usize::from(request.channel) != index + 1 {
            return Err(Invalid::Channel);
        }
        let stage = scale.select(index, request.min_mv, request.max_mv, request.divisor)?;
        if stage.coarse_fallback {
            return Err(Invalid::CoarseFallback);
        }
        if stage.fine_fallback {
            return Err(Invalid::FineFallback);
        }
        Ok(Input {
            request,
            coarse: stage.coarse,
            level: stage.level,
            coarse_word: stage.coarse_word,
            fine_word: stage.fine_word,
        })
    };
    Ok([input(0)?, input(1)?])
}
