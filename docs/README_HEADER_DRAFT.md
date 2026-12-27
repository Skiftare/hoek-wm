# README first screen — future 0.2.x draft

This is a proposed replacement for the first screen of the root README, **not** a release announcement. Copy only the block between the comments into the root `README.md`. The paths are relative to the repository root. Preserve the existing installation, keyboard profiles, configuration, architecture, build instructions, compatibility/recovery and trust documentation below. Keep the existing Defender warning in the installation section verbatim. Replace the illustrative image with a real, independently verified Windows capture only when available; do not describe the blueprint as a screenshot or claim timings and resource measurements.

<!-- BEGIN ROOT README HEADER -->

<p align="center">
  <img src="docs/brand/hoek-wordmark.svg" width="352" alt="Hoek: угловатый знак H и геометрическое название">
</p>

<h1 align="center">hoek-wm</h1>
<p align="center"><strong>Скроллинг-тайлер для Windows 10 и 11.</strong><br>
Колонки, клавиатурное управление и прямые настраиваемые углы. Explorer и DWM остаются на месте.</p>
<p align="center">
<a href="#установка-и-первый-запуск">Установка</a> ·
<a href="#первые-клавиши">Быстрый старт</a> ·
<a href="ARCHITECTURE.md">Архитектура</a> ·
<a href="docs/VALIDATION.md">Проверка</a>
</p>

> **Внимание:** выпуск 0.1.1-alpha.1 сообщил о срабатывании Defender (Trojan:Script/Wacatac.C!ml). Не запускай заблокированный файл и не отключай защиту. Новые бинарные релизы приостановлены до независимой проверки; [подробности](docs/RELEASES.md).

![Схема интерфейса, не скриншот: горизонтальные колонки окон, вертикальный стек терминала и заметок, опциональная нижняя панель](docs/brand/interface-blueprint.svg)

_Концептуальная схема, не снимок работающей программы. Внешний вид и поведение чужих окон ограничены Windows. Проверка на реальных экранах Windows 10/11 и ThinkPad ещё требуется._

**Ранний прототип Windows x64.** Исходники ветки разработки не означают, что такой бинарник выпущен или проверен на рабочем столе. Панель выключена по умолчанию. Цель: минимум фоновой работы; меньший расход ресурсов, чем у обычной Windows, не заявлен.

<!-- END ROOT README HEADER -->

## Brand assets

- `docs/brand/hoek-mark.svg`: квадратный оригинальный знак H; два прямоугольных фрагмента — янтарный и тёпло-белый.
- `docs/brand/hoek-wordmark.svg`: фиксированный геометрический логотип; векторные контуры букв нарисованы вручную, не требуются внешние шрифты или чужие логотипы.
- `docs/brand/interface-blueprint.svg`: собственная концептуальная схема без заимствованного интерфейса, screenshots или чужих товарных знаков; пример данных вымышлен. Сама схема помечена «NOT A SCREENSHOT», а подпись и alt повторяют это.
- Graphite `#1B1B1D`, warm white `#ECE8E1`, amber `#C69B64`, muted `#A09A92`. Относительный контраст на graphite: примерно 14.08:1, 6.78:1 и 6.17:1 соответственно; на поверхности `#252529` — 12.50:1, 6.02:1 и 5.48:1. Углы прямые, без градиентов, внешних ресурсов и сценариев.
- До выбора владельцем лицензии не объявлять самостоятельное право на распространение, не менять существующие лицензионные формулировки.
