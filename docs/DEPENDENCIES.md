# Сторонние зависимости и источники Hoek

Концептуальные ориентиры перечислены в [ROADMAP](../ROADMAP.md) и README. Они не означают, что Hoek включает исходный код Niri, Wiri, LeopardWM, GlazeWM, Komorebi, THide или YASB. Ниже — новые фактические зависимости 0.1.5 и объём проверки. Собственный код Hoek лицензирован по [MIT](../LICENSE). Сторонние зависимости остаются под своими лицензиями; при выпуске бинарного дистрибутива требуется полный перечень и соответствующие уведомления.

## Native desktop bridge (0.1.5)

- **winvd 0.0.48-extra.2**, MIT: [Lej77/VirtualDesktopAccessor, точный исходный commit](https://github.com/Lej77/VirtualDesktopAccessor/tree/858c878060bce939c0fb012404407ddfa1593eb7), Git revision 858c878060bce939c0fb012404407ddfa1593eb7. Используется только feature multiple-windows-versions, default-features=false. Полное исходное уведомление MIT находится в [NATIVE_DESKTOPS](NATIVE_DESKTOPS.md) и включается в дистрибутив.
- **windows 0.58.0** и соответствующие windows-core, windows-implement, windows-interface 0.58.0, windows-result 0.2.0, windows-strings 0.1.0: [Microsoft windows-rs](https://github.com/microsoft/windows-rs), MIT OR Apache-2.0.
- **macro_rules_attribute 0.2.3**, **macro_rules_attribute-proc_macro 0.2.3**: [Daniel Henry-Mantilla](https://github.com/danielhenrymantilla/macro_rules_attribute-rs), Apache-2.0 OR MIT OR Zlib.
- **pastey 0.2.4**: [as1100k/pastey](https://github.com/as1100k/pastey), MIT OR Apache-2.0.

### Проверка происхождения

1. Архив точного winvd commit проверен по официальному GitHub recursive tree: все 51 исходный файл совпали по Git blob SHA-1. Cargo.lock разрешён обычным Cargo, Git URL + revision + commit совпадают с проверенным исходником. Нет стороннего готового DLL.
2. У root library winvd нет build.rs. В upstream есть отдельный workspace-member dll с build.rs и отдельные тестовые/демонстрационные утилиты; они не являются зависимостями Hoek и не собираются. Upstream feature integration-tests не включён, его тесты не запускаются: некоторые из них специально перезапускают Explorer.
3. Проверка исходников обнаружила локальный Windows COM и чтение HKLM UBR для определения версии Windows; debug log использует локальный OutputDebugStringW. Не обнаружено сетевых запросов, runtime telemetry, запуска сторонних процессов или требования повышения прав в используемой библиотеке. Это статическая проверка, не формальное доказательство отсутствия вредоносного кода. Не включаем upstream DesktopEventThread с THREAD_PRIORITY_TIME_CRITICAL: Hoek использует ограниченные обращения своего адаптера. Undocumented COM требует отдельного version gate приложения и проверки реальных Windows builds; автоматическое использование latest vtable при неизвестной версии неприемлемо.
4. Все девять новых crates.io archives сверены SHA-256 по Cargo.lock. У этих девяти пакетов нет custom-build target; macro_rules_attribute-proc_macro, pastey, windows-implement и windows-interface — compile-time proc macros. Pastey поддерживает подстановку явно указанной переменной окружения в макросе; в проверенном коде winvd нет её вызова. Секреты релизной подписи не передаются в build job.
5. Lockfile сохранил все прежние package versions/checksums; добавлены только десять перечисленных пакетов, прежние зависимости не удалены и не обновлены. Прежние registry packages остаются в Cargo.lock. Данная записка проверяет именно добавления 0.1.5, не подменяет полный SBOM/license audit всего приложения перед распространением.

### Контрольные суммы новых crates.io packages

| Пакет | Версия | SHA-256 архива |
|---|---|---|
| macro_rules_attribute | 0.2.3 | b3ae8f6d608c795738406608304d30a2dfbdc8e58e44f7ba43236da5208ded3c |
| macro_rules_attribute-proc_macro | 0.2.3 | fc04a4c58212d57930a24bf47d3fa87485264a3a054e9c10e042eb373573ad3c |
| pastey | 0.2.4 | 7a28d003a040eac4d70a6c40185593e79451f27a6e870dcdfb90b53fa7b2083b |
| windows | 0.58.0 | dd04d41d93c4992d421894c18c8b43496aa748dd4c081bac0dc93eb0489272b6 |
| windows-core | 0.58.0 | 6ba6d44ec8c2591c134257ce647b7ea6b20335bf6379a27dac5f1641fcf59f99 |
| windows-implement | 0.58.0 | 2bbd5b46c938e506ecbce286b6628a02171d56153ba733b6c741fc627ec9579b |
| windows-interface | 0.58.0 | 053c4c462dc91d3b1504c6fe5a726dd15e216ba718e84a0e46a88fbe5ded3515 |
| windows-result | 0.2.0 | 1d1043d8214f791817bab27572aaa8af63732e11bf84aa21a45a78d6c317ae0e |
| windows-strings | 0.1.0 | 4cd9b125c486025df0eabcb585e62173c6c9eddcec5d117d3b6e8c30e2ee4d10 |

## Лицензионные уведомления новых registry packages

При доступности альтернативной MIT-лицензии в данном дистрибутиве используется её вариант. Тексты ниже взяты из точных скачанных и проверенных архивов. Для всех шести перечисленных windows-rs пакетов файлы license-mit побайтно одинаковы; для обоих macro_rules_attribute packages также одинаковы. MIT notice winvd находится в NATIVE_DESKTOPS.md.

### Microsoft windows-rs

```text
    MIT License

    Copyright (c) Microsoft Corporation.

    Permission is hereby granted, free of charge, to any person obtaining a copy
    of this software and associated documentation files (the "Software"), to deal
    in the Software without restriction, including without limitation the rights
    to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
    copies of the Software, and to permit persons to whom the Software is
    furnished to do so, subject to the following conditions:

    The above copyright notice and this permission notice shall be included in all
    copies or substantial portions of the Software.

    THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
    IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
    FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
    AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
    LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
    OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
    SOFTWARE
```

### macro_rules_attribute и macro_rules_attribute-proc_macro

```text
MIT License

Copyright (c) 2019 Daniel Henry-Mantilla <daniel.henry.mantilla@gmail.com>

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

### pastey

```text
Permission is hereby granted, free of charge, to any
person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the
Software without restriction, including without
limitation the rights to use, copy, modify, merge,
publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software
is furnished to do so, subject to the following
conditions:

The above copyright notice and this permission notice
shall be included in all copies or substantial portions
of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF
ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED
TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A
PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT
SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR
IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE.
```

Уведомления должны сопровождать распространение соответствующих зависимостей. Не удалять их при упаковке. Публикация новых бинарников остаётся заблокирована до независимого security review и проверки точных артефактов; статическая проверка происхождения и лицензий не снимает детекцию Defender.


## Проверка лицензий перед выпуском (0.5.4)

Прямые зависимости serde, toml, toml_edit, tempfile, winapi, windows, windows-sys, sha2, serde_json и reqwest имеют MIT/Apache-2.0 лицензирование; ed25519-dalek 2.2.0 — BSD-3-Clause, winvd — MIT. Сохранить соответствующие оригинальные условия и уведомления. Транзитивные примеры: ring 0.17.14 (Apache-2.0 AND ISC), rustls 0.23.49 (Apache-2.0 OR ISC OR MIT). NSIS и встроенный LZMA имеют самостоятельные условия, см. [NSIS License](https://nsis.sourceforge.io/License). Это неполный обзор; до любого Setup/ZIP нужен inventory точного набора распространяемых зависимостей, их лицензий и уведомлений. Не считать MIT проекта лицензией на сторонние файлы.
