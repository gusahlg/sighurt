# Sighurt's patch of stylo 0.22.0

This directory is the crates.io source of stylo 0.22.0 (Servo 0.7's style engine, the version in
`Cargo.lock`), including the MPL-2.0 notices on its sources. The workspace uses it through
`[patch.crates-io]`. One function is changed, and the change is upstream's own.

## Finished animations that fill forwards are kept (`matching.rs`)

`process_animations_for_style` (the Servo half) removed every finished animation from an
element's animation set each time the element was restyled. The end values of an animation
with `animation-fill-mode: forwards` or `both` are in the element's style only through that
set, so they held until the element's next full restyle and were then gone: with the same
`animation-name` in the old and the new style no animation is started again, and the element
stays as if it had never been animated. A stylesheet added to the page restyles everything, and
then the animation ran once more from its start.

The user met it on stardance.hackclub.com (5 December 2026): the page covers itself with a dark
loading screen that it removes only with
`animation: app-loading-out 200ms ease 300ms forwards` (`to { opacity: 0; visibility: hidden }`).
In Servo the cover went at 1.2 s and was back at 1.5 s, for good: "much of the website
completely dark". A page that fades its content in the same way goes blank instead.

The fix is the one in servo/stylo's `main` (read on 5 December 2026), word for word: a finished
animation stays in the set while its fill mode is `forwards` or `both`.

Regression check: `apps/sighurt-browser/tests/engines.sh OUT style` (`pages/fill.html`: a cover
faded out and a text faded in, each with `forwards`, keep their end state when a stylesheet is
added and when a class of theirs changes).

Changing this crate rebuilds stylo and everything of Servo above it, which is nearly all of it.
