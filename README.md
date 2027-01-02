<p align="center"><img src=".github/readme/banner.svg" alt="eos-orbutils: The desktop of E-OS" width="100%"></p>

![fork of: redox-os/orbutils](.github/readme/fork.svg) ![license: MIT, GPL-3.0](.github/readme/license.svg) ![branch: master](.github/readme/branch.svg)

[**E-OS**](https://gitlab.com/E-ForgeDev/e-os) · [**Upstream**](https://gitlab.redox-os.org/redox-os/orbutils) · [**Polski**](README.pl.md)

The parts of the Grafit desktop: the login screen, the dock, the top bar, the launcher, settings and notifications.

## Place in the system

```text
eos-bootloader → eos-kernel → eos-base → eos-orbital → eos-orbutils
```

## What we changed and why

| Area | Change | Why |
|---|---|---|
| Desktop | A dock and a top bar instead of the bottom bar; a launcher that searches as you type | Programs are quicker to find |
| Login | The same password rule as in the terminal, clear messages, a way back, a choice of keyboard layout | A typing mistake can be corrected |
| Clock | Follows the time zone | It shows local time |
| New parts | `eos-settings` and the notifications `eos-notifyd` | They did not exist upstream |

These are the main ones. Everything we added is in the [history of `master`](https://gitlab.com/E-ForgeDev/eos-orbutils/-/commits/master).

## Build

The main repository builds it as part of the system, from [`recipes/gui/orbutils/recipe.toml`](https://gitlab.com/E-ForgeDev/e-os/-/blob/main/recipes/gui/orbutils/recipe.toml):

```sh
git clone https://gitlab.com/E-ForgeDev/e-os.git && cd e-os
bash scripts/eos-build.sh x86_64
```

---

[Report a vulnerability](https://gitlab.com/E-ForgeDev/e-os/-/blob/main/SECURITY.md) · MIT and GPL-3.0, as upstream · Developed on GitLab, copied to GitHub
