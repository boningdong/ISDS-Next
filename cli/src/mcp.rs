//! One stdio connection corresponds to exactly one shared AI peer.
mod protocol;
#[cfg_attr(windows, path = "mcp/windows_stdio.rs")]
mod stdio;
#[cfg(test)]
mod tests;
mod tools;

use crate::{
    Failure, Output,
    arguments::{Backend, Request},
};
use isds_session::{Role, SharedClient};

pub fn execute(request: Request, backend: Backend) -> Result<Output, Failure> {
    let stop = crate::interrupt::install()?;
    let (host, client) =
        isds_session::start_shared(backend.live()?, request.initial(backend)?, Role::Ai)?;
    run(host, client, |client, owner| {
        stdio::serve(client, owner, stop)
    })
}

fn run(
    host: Option<isds_session::LiveHost>,
    mut client: SharedClient,
    serve: impl FnOnce(&mut SharedClient, bool) -> Result<(), Failure>,
) -> Result<Output, Failure> {
    let result = serve(&mut client, host.is_some());
    drop(client);
    if let Some(owner) = host {
        crate::record::shutdown::combine(result, owner.shutdown())?;
    } else {
        result?;
    }
    Ok(Output::Interactive)
}
