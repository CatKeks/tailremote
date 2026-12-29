# Upstream Skill Provenance — `ui-ux-pro-max`

- **Installed Skill Path**: `.agents/skills/ui-ux-pro-max/` (Antigravity / Generic Agent standard layout per upstream `src/ui-ux-pro-max/templates/platforms/agent.json`)
- **Upstream Repository**: https://github.com/nextlevelbuilder/ui-ux-pro-max-skill
- **Pinned Commit SHA**: `c5bf3c9af7498dd38ffc0cf74b3c244208d42ea6`
- **License**: MIT License (full upstream text preserved in [`LICENSE`](LICENSE))
- **Installation Method**: Manual selective copy of audited text/CSV/stdlib-Python files only; no external install scripts (`npx`/`npm`/shell) or global packages were executed.
- **Included Files**:
  - `SKILL.md`, `LICENSE`, `references/pro-rules.md`, `references/quick-reference.md`
  - `scripts/{search.py, core.py, design_system.py, reasoning_contract.py}` (audited: pure Python 3 stdlib, zero network or subprocess execution)
  - `data/{app-interface.csv, catalog-summary.json, charts.csv, colors.csv, icons.csv, landing.csv, motion.csv, products.csv, styles.csv, typography.csv, ui-reasoning.csv, ux-guidelines.csv}`
  - `data/stacks/{winui.csv, swiftui.csv, avalonia.csv, html-tailwind.csv}`
- **Companion Reference Material (NOT an installed skill)**:
  - `https://github.com/21ar/open-ui` (MIT License, commit `0893fb620189901d166da397217be5c59f8223b1`) is a curated real-world UI interaction & `DESIGN.md` reference collection (not an agent skill). Its official guides (`AI.md`, `Linear`, `Nothing X`, `Discord`, `Cursor`, `Endel`, `1Password`, `Slack`) were consulted directly as design/interaction reference material without installing it as a skill.
