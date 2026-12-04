# Learn each series' intro from audio Reel has already matched

Intro detection needed a Comparison Episode in the same folder, so an Episode alone in its folder never got a Skip Prompt, even after Reel had seen the same intro many times. Reel now keeps a Learned Intro for each series and season, taken from a Saved Intro or from an intro found with a Comparison Episode, and searches for it when comparison finds nothing. It reuses the existing audio fingerprint, needs no network and no new dependency, and accepts a match only when it covers at least 60% of the stored fingerprint. A series Reel has never learned still gets no intro when its Episode is alone; Reel says so instead of guessing.

## Considered options

- Chromaprint. On the held-out pair, a Learned Intro matched with Chromaprint stopped 21 seconds short in both directions, while the existing fingerprint was within 0.3 seconds. It was better on some generated audio, which does not justify a new dependency.
- Reading one file alone, from black frames and gaps in subtitles. It found the intro in all three local Episodes, but the rule was written after looking at all three, needs text subtitles and a video decode, and had only one film with subtitles as evidence against wrong prompts. A wrong Skip Prompt is worse than a missing one.
- Online intro databases. They need network access and a series identifier that Reel can only look up by sending the series name from the file name. None documents how to match a particular Release beyond its duration, and for the local files they disagreed with each other, in one case marking the recap as the intro.

## Evidence

On a held-out pair of Episodes from one series, a Saved Intro from either Episode found the other's intro within 0.3 seconds of hand-labelled boundaries. Learned Intros matched nothing in other series, in 96 searches of film audio, or in 216 generated searches across series. They missed 3 of 40 generated searches that held the same theme. No real series without an intro, changed intro audio, new season, or second Release was available to test.
