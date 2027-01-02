<p align="center"><img src=".github/readme/banner.pl.svg" alt="eos-orbutils: Pulpit E-OS" width="100%"></p>

![fork of: redox-os/orbutils](.github/readme/fork.svg) ![license: MIT, GPL-3.0](.github/readme/license.svg) ![branch: master](.github/readme/branch.svg)

[**E-OS**](https://gitlab.com/E-ForgeDev/e-os) · [**Upstream**](https://gitlab.redox-os.org/redox-os/orbutils) · [**English**](README.md)

Części pulpitu Grafit: ekran logowania, dok, górny pasek, menu programów, ustawienia i powiadomienia.

## Miejsce w systemie

```text
eos-bootloader → eos-kernel → eos-base → eos-orbital → eos-orbutils
```

## Co zmieniliśmy i dlaczego

| Obszar | Zmiana | Po co |
|---|---|---|
| Pulpit | Dok i górny pasek zamiast dolnego; menu programów szuka podczas pisania | Programy łatwiej znaleźć |
| Logowanie | Ta sama zasada haseł co w terminalu, jasne komunikaty, powrót i wybór układu klawiatury | Pomyłkę można poprawić |
| Zegar | Uwzględnia strefę czasową | Pokazuje czas lokalny |
| Nowe części | `eos-settings` i powiadomienia `eos-notifyd` | Nie było ich w upstreamie |

To najważniejsze zmiany. Wszystko, co dodaliśmy, jest w [historii gałęzi `master`](https://gitlab.com/E-ForgeDev/eos-orbutils/-/commits/master).

## Budowa

Buduje je główne repozytorium jako część systemu, według [`recipes/gui/orbutils/recipe.toml`](https://gitlab.com/E-ForgeDev/e-os/-/blob/main/recipes/gui/orbutils/recipe.toml):

```sh
git clone https://gitlab.com/E-ForgeDev/e-os.git && cd e-os
bash scripts/eos-build.sh x86_64
```

---

[Zgłoś lukę w zabezpieczeniach](https://gitlab.com/E-ForgeDev/e-os/-/blob/main/SECURITY.md) · MIT i GPL-3.0, jak upstream · Rozwijane na GitLabie, kopia na GitHubie
