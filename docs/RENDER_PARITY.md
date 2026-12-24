# Tau renderer migration
Source: Tau baseline 6b9cfc2f2b6532649c9c4aa35649d047288e6999.
- stage-options.ts: side -pi/4, vertical pi/6, fit margin 0.1.
- post-processing-settings.ts: AO enabled, display-space composite, WebGL intensity 3, falloff 0.2, full resolution, denoise radius 3 CSS px.
- packages/ui/src/styles/tokens.css: neutral light palette OKLCH L 1, .965, .9, .16; accent .935.
This batch implements initial camera angles, per-frame orbit delta, pan and light theme tokens. Fit scale remains approximate. Dark theme, docking, native depth/PBR, GTAO, FXAA, icons and Windows image parity remain pending. No visual parity claim.
