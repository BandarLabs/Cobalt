# Runtime HTTPS transport

Cobalt applications submit tasks to the runtime. This crate performs authorized
network requests with TLS verification, bounded response sizes, cancellation and
connection deadlines. Applications must not call it directly or receive resolved
credential values.

## Requests with a body

`post_controlled` preserves the existing POST interface, including the explicit
retained-request mode used for long-lived seeks. `write_controlled` accepts a
closed `WriteMethod` (`Post`, `Put` or `Patch`) and otherwise uses the same
credential, header, size, deadline and cancellation checks.

PUT and PATCH send one request on a fresh connection. They do not follow
redirects or automatically resend a body after a connection failure. A lost
response does not establish whether the server applied a change. Callers must
reconcile server state or use an API's documented idempotency mechanism before
retrying a mutation. PUT/PATCH refuse retained-request mode before network I/O.

The runtime must authorize the exact method, URL, body and credential before
calling this API. A POST credential grant does not authorize PUT or PATCH.
The SDK exposes `Task::Update` with `UpdateMethod::Put` or `Patch`. Both the
simulator and native runtime dispatch it through a separate update backend.
Provider credentials require a reviewed method/body/destination grant. Miniflux
permits bounded entry PUTs through its server-bound token policy; other existing
provider grants do not inherit that permission. The SDK retry helper never silently
replays an update after an uncertain failure.

## One connection for many requests

A `Fetch` and a framed request offer HTTP/2 when they connect. If the server
takes it, all of them to that host and port share the connection. It has no
thread of its own: whichever request is waiting reads for all of them. Its
answer is written out as an HTTP/1.1 one and then goes through the same checks
of status, redirect, coding and size, so no rule exists twice.

Anything that goes wrong before the server has answered sends the request over
HTTP/1.1 instead, or once more if the server cannot have acted on it. A request
that may change something is never sent a second time unless the server said
that it had not read the first. Connections are kept apart by what their address
was checked for, and one that is idle for a minute is closed.

PUT, PATCH, plain posts, lines, streams, the relay and bodies past 64 KB stay
on HTTP/1.1.

`examples/fetch_page.rs` measures how long the files of a page take.

## Validation

Run `cargo test -p kobo-net`. Local TLS fixtures verify the HTTP verb, UTF-8 body
length, credential header, success response, authentication failures, rate-limit
delay, response ceiling, lost response and redirect refusal. Fixture journeys
run serially to avoid saturating the process-wide bounded resolver queue with
unrelated tests. Clients and servers within each journey still run concurrently;
unit tests separately exercise resolver overload, cancellation and cleanup.
