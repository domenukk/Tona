import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/material.dart';

import '../../features/preferences/theme_manager.dart';
import '../widgets/tona_tin_reel.dart';

part 'tona_svg_parser_part.dart';
part 'tona_icons_paths_part.dart';

/// Bespoke SVG vector icons for Tona Studio.
/// Zero external web-font dependencies, resolution-independent, Skia GPU accelerated.
enum TonaIcon {
  play(
    'play',
    'Play',
    'M8 5.14v13.72a1 1 0 001.5.86l11-6.86a1 1 0 000-1.72l-11-6.86a1 1 0 00-1.5.86z',
  ),
  pause(
    'pause',
    'Pause',
    'M6 5a2 2 0 012-2h1a2 2 0 012 2v14a2 2 0 01-2 2H8a2 2 0 01-2-2V5zm7 0a2 2 0 012-2h1a2 2 0 012 2v14a2 2 0 01-2 2h-1a2 2 0 01-2-2V5z',
  ),
  stop(
    'stop',
    'Stop',
    'M6 6a2 2 0 012-2h8a2 2 0 012 2v12a2 2 0 01-2 2H8a2 2 0 01-2-2V6z',
  ),
  bolt(
    'bolt',
    'Lightning Bolt',
    'M11 21l1-7H7.5a1 1 0 01-.8-1.6l8-10A1 1 0 0116.5 3L13 11h4.5a1 1 0 01.8 1.6l-6.5 8.4z',
  ),
  sparkles(
    'sparkles',
    'AI Co-Producer',
    'M11 2l1.8 5.2L18 9l-5.2 1.8L11 16l-1.8-5.2L4 9l5.2-1.8L11 2zm7.5 12l1.1 2.9L22.5 18l-2.9 1.1L18.5 22l-1.1-2.9L14.5 18l2.9-1.1L18.5 14z',
  ),
  piano(
    'piano',
    'Piano Roll',
    'M4 4a2 2 0 00-2 2v12a2 2 0 002 2h16a2 2 0 002-2V6a2 2 0 00-2-2H4zm1 2h2v7h1V6h2v7h1V6h3v7h1V6h2v7h1V6h2v12h-3v-4h-1v4h-2v-4h-1v4h-3v-4h-1v4H8v-4H7v4H5V6z',
  ),
  grid(
    'grid',
    'Drum Grid',
    'M4 4h6v6H4V4zm10 0h6v6h-6V4zM4 14h6v6H4v-6zm10 0h6v6h-6v-6z',
  ),
  timeline(
    'timeline',
    'Arranger Timeline',
    'M3 3h2v18H3V3zm5.5 1h6A1.5 1.5 0 0116 5.5v1A1.5 1.5 0 0114.5 8h-6A1.5 1.5 0 017 6.5v-1A1.5 1.5 0 018.5 4zm3 6h8a1.5 1.5 0 011.5 1.5v1a1.5 1.5 0 01-1.5 1.5h-8a1.5 1.5 0 01-1.5-1.5v-1A1.5 1.5 0 0111.5 10zm-3 6h9a1.5 1.5 0 011.5 1.5v1a1.5 1.5 0 01-1.5 1.5h-9A1.5 1.5 0 017 18.5v-1A1.5 1.5 0 018.5 16z',
  ),
  sliders(
    'sliders',
    'FX Rack & Sliders',
    'M3 4h3v2H3V4zm4-2h3v6H7V2zm4 2h10v2H11V4zM3 11h10v2H3v-2zm11-2h3v6h-3V9zm4 2h3v2h-3v-2zM3 18h5v2H3v-2zm6-2h3v6H9v-6zm4 2h8v2h-8v-2z',
  ),
  widgets(
    'widgets',
    'DSP Modules',
    'M4.5 3h4A1.5 1.5 0 0110 4.5v4A1.5 1.5 0 018.5 10h-4A1.5 1.5 0 013 8.5v-4A1.5 1.5 0 014.5 3zm0 10h4a1.5 1.5 0 011.5 1.5v4a1.5 1.5 0 01-1.5 1.5h-4A1.5 1.5 0 013 18.5v-4A1.5 1.5 0 014.5 13zm10 0h4a1.5 1.5 0 011.5 1.5v4a1.5 1.5 0 01-1.5 1.5h-4a1.5 1.5 0 01-1.5-1.5v-4a1.5 1.5 0 011.5-1.5zM16.5 2L21 6.5 16.5 11 12 6.5 16.5 2z',
  ),
  oscilloscope(
    'oscilloscope',
    'Oscilloscope Wave',
    'M2 12c2.5-7 5-7 7.5 0s5 7 7.5 0 3.5-3 5-3v2c-1.2 0-2.5 1.5-4 4.5s-5 7-7.5 0-5-7-7.5 0-2.5 2-3 2v-2c.7 0 1.5-.5 2-1.5z',
  ),
  equalizer(
    'equalizer',
    'Spectrum Equalizer',
    'M4 18h2V8H4v10zm5 2h2V4H9v16zm5-6h2v-4h-2v4zm5 4h2V6h-2v12z',
  ),
  close(
    'close',
    'Close',
    'M19 6.41L17.59 5 12 10.59 6.41 5 5 6.41 10.59 12 5 17.59 6.41 19 12 13.41 17.59 19 19 17.59 13.41 12z',
  ),
  info(
    'info',
    'Information',
    'M12 2C6.48 2 2 6.48 2 12s4.48 10 10 10 10-4.48 10-10S17.52 2 12 2zm1 15h-2v-6h2v6zm0-8h-2V7h2v2z',
  ),
  hash(
    'hash',
    'Session Hash',
    'M10 4v3H7v2h3v6H7v2h3v3h2v-3h4v3h2v-3h3v-2h-3V9h3V7h-3V4h-2v3h-4V4h-2zm2 5h4v6h-4V9z',
  ),
  checkCircle(
    'checkCircle',
    'Success Check',
    'M12 2C6.48 2 2 6.48 2 12s4.48 10 10 10 10-4.48 10-10S17.52 2 12 2zm-2 15l-5-5 1.41-1.41L10 14.17l7.59-7.59L19 8l-9 9z',
  ),
  warning(
    'warning',
    'Warning',
    'M1 21h22L12 2 1 21zm12-3h-2v-2h2v2zm0-4h-2v-4h2v4z',
  ),
  arrowUp(
    'arrowUp',
    'Move Up',
    'M12 4l-7 7 1.41 1.41L11 7.83V20h2V7.83l4.59 4.58L19 11l-7-7z',
  ),
  arrowDown(
    'arrowDown',
    'Move Down',
    'M12 20l7-7-1.41-1.41L13 16.17V4h-2v12.17l-4.59-4.58L5 13l7 7z',
  ),
  touchApp(
    'touchApp',
    'Touch Lens',
    'M9 11.24V7.5a2.5 2.5 0 015 0v3.74c1.21-.81 2-2.18 2-3.74a4.5 4.5 0 00-9 0c0 1.56.79 2.93 2 3.74zm9.84 4.63l-4.54-2.26c-.17-.07-.35-.11-.54-.11H13v-6c0-.83-.67-1.5-1.5-1.5S10 6.67 10 7.5v10.74l-3.43-.72c-.08-.01-.15-.03-.24-.03-.31 0-.59.13-.79.33l-.79.8 4.94 4.94c.27.27.65.44 1.06.44h6.79c.75 0 1.33-.55 1.44-1.28l.75-5.27c.01-.07.02-.14.02-.2 0-.62-.38-1.16-.91-1.38z',
  ),
  code(
    'code',
    'Code Editor',
    'M9.4 16.6L4.8 12l4.6-4.6L8 6l-6 6 6 6 1.4-1.4zm5.2 0l4.6-4.6-4.6-4.6L16 6l6 6-6 6-1.4-1.4z',
  ),
  autoFix(
    'autoFix',
    'Quick Fix',
    'M7.5 5.6L5 7l1.4-2.5L5 2l2.5 1.4L10 2 8.6 4.5 10 7 7.5 5.6zm12 9.8l-2.5 1.4 1.4-2.5-1.4-2.5 2.5 1.4 2.5-1.4-1.4 2.5 1.4 2.5-2.5-1.4zM14.37 7.29l2.34 2.34-11.4 11.4-2.34-2.34 11.4-11.4zm2.83-2.83a.996.996 0 011.41 0l1.41 1.41c.39.39.39 1.02 0 1.41l-1.83 1.83-2.82-2.82 1.83-1.83z',
  ),
  hub(
    'hub',
    'Collab Hub',
    'M12 4a3 3 0 100 6 3 3 0 000-6zm-6 10a3 3 0 100 6 3 3 0 000-6zm12 0a3 3 0 100 6 3 3 0 000-6zM11 9.82V12H6.5a1.5 1.5 0 00-1.5 1.5V14h2v-.5h4v2.68a3 3 0 001 0V13.5h4v.5h2v-.5a1.5 1.5 0 00-1.5-1.5H13V9.82a3 3 0 00-2 0z',
  ),
  musicLibrary(
    'musicLibrary',
    'Music Library',
    'M12 3v10.55c-.59-.34-1.27-.55-2-.55-2.21 0-4 1.79-4 4s1.79 4 4 4 4-1.79 4-4V7h4V3h-6z',
  ),
  circle('circle', 'Dot Indicator', 'M12 2a10 10 0 100 20 10 10 0 000-20z'),
  userPin(
    'userPin',
    'Peer Presence',
    'M12 2a6 6 0 00-6 6c0 4.5 6 11 6 11s6-6.5 6-11a6 6 0 00-6-6zm0 8.5a2.5 2.5 0 110-5 2.5 2.5 0 010 5z',
  ),
  waveform(
    'waveform',
    'Sample Waveform & Chopper',
    'M3 10h2v4H3v-4zm4-5h2v14H7V5zm4 3h2v8h-2V8zm4-6h2v20h-2V2zm4 7h2v6h-2V9z',
  ),
  add('add', 'Add Item', 'M19 13h-6v6h-2v-6H5v-2h6V5h2v6h6v2z'),
  search(
    'search',
    'Search Disk Catalog',
    'M15.5 14h-.79l-.28-.27A6.471 6.471 0 0016 9.5 6.5 6.5 0 109.5 16c1.61 0 3.09-.59 4.23-1.57l.27.28v.79l5 4.99L20.49 19l-4.99-5zm-6 0C7.01 14 5 11.99 5 9.5S7.01 5 9.5 5 14 7.01 14 9.5 11.99 14 9.5 14z',
  ),
  settings(
    'settings',
    'Studio Preferences',
    'M19.14 12.94c.04-.3.06-.61.06-.94 0-.32-.02-.64-.07-.94l2.03-1.58c.18-.14.23-.41.12-.61l-1.92-3.32c-.12-.22-.37-.29-.59-.22l-2.39.96c-.5-.38-1.03-.7-1.62-.94l-.36-2.54c-.04-.24-.24-.41-.48-.41h-3.84c-.24 0-.43.17-.47.41l-.36 2.54c-.59.24-1.13.57-1.62.94l-2.39-.96c-.22-.08-.47 0-.59.22L2.74 8.87c-.12.21-.08.47.12.61l2.03 1.58c-.05.3-.09.63-.09.94s.02.64.07.94l-2.03 1.58c-.18.14-.23.41-.12.61l1.92 3.32c.12.22.37.29.59.22l2.39-.96c.5.38 1.03.7 1.62.94l.36 2.54c.05.24.24.41.48.41h3.84c.24 0 .44-.17.47-.41l.36-2.54c.59-.24 1.13-.56 1.62-.94l2.39.96c.22.08.47 0 .59-.22l1.92-3.32c.12-.22.07-.47-.12-.61l-2.01-1.58zM12 15.6c-1.98 0-3.6-1.62-3.6-3.6s1.62-3.6 3.6-3.6 3.6 1.62 3.6 3.6-1.62 3.6-3.6 3.6z',
  ),
  palette(
    'palette',
    'Theme Palette',
    'M12 3a9 9 0 000 18c.83 0 1.5-.67 1.5-1.5 0-.39-.15-.74-.39-1.01-.23-.26-.38-.61-.38-.99 0-.83.67-1.5 1.5-1.5H16c2.76 0 5-2.24 5-5 0-4.42-4.03-8-9-8zm-5.5 9c-.83 0-1.5-.67-1.5-1.5S5.67 9 6.5 9 8 9.67 8 10.5 7.33 12 6.5 12zm3-4C8.67 8 8 7.33 8 6.5S8.67 5 9.5 5s1.5.67 1.5 1.5S10.33 8 9.5 8zm5 0c-.83 0-1.5-.67-1.5-1.5S13.67 5 14.5 5s1.5.67 1.5 1.5S15.33 8 14.5 8zm3 4c-.83 0-1.5-.67-1.5-1.5S16.67 9 17.5 9s1.5.67 1.5 1.5-.67 1.5-1.5 1.5z',
  ),
  headphones(
    'headphones',
    'Cue Solo Headphones',
    'M12 3a9 9 0 00-9 9v7c0 1.1.9 2 2 2h4v-8H5v-1c0-3.87 3.13-7 7-7s7 3.13 7 7v1h-4v8h4c1.1 0 2-.9 2-2v-7a9 9 0 00-9-9z',
  ),
  link(
    'link',
    'Tempo Link Sync',
    'M3.9 12c0-1.71 1.39-3.1 3.1-3.1h4V7H7c-2.76 0-5 2.24-5 5s2.24 5 5 5h4v-1.9H7c-1.71 0-3.1-1.39-3.1-3.1zM8 13h8v-2H8v2zm9-6h-4v1.9h4c1.71 0 3.1 1.39 3.1 3.1s-1.39 3.1-3.1 3.1h-4V17h4c2.76 0 5-2.24 5-5s-2.24-5-5-5z',
  ),
  refresh(
    'refresh',
    'Reset Defaults',
    'M17.65 6.35A7.958 7.958 0 0012 4c-4.42 0-7.99 3.58-7.99 8s3.57 8 7.99 8c3.73 0 6.84-2.55 7.73-6h-2.08A5.99 5.99 0 0112 18c-3.31 0-6-2.69-6-6s2.69-6 6-6c1.66 0 3.14.69 4.22 1.78L13 11h7V4l-2.35 2.35z',
  ),
  splitView(
    'splitView',
    'Dual Stacked View',
    'M4 5v14h7V5H4zm9 0v14h7V5h-7zM2 3h20v18H2V3z',
  ),
  dragHandle('dragHandle', 'Resize Handle', 'M20 9H4v2h16V9zM4 15h16v-2H4v2z'),
  flag(
    'flag',
    'Transient Marker Flag',
    'M14.4 6L14 4H5v17h2v-7h5.6l.4 2h7V6h-5.6z',
  ),
  volumeUp(
    'volumeUp',
    'Audio Test Tone',
    'M3 9v6h4l5 5V4L7 9H3zm13.5 3c0-1.77-1.02-3.29-2.5-4.03v8.05c1.48-.73 2.5-2.25 2.5-4.02zM14 3.23v2.06c2.89.86 5 3.54 5 6.71s-2.11 5.85-5 6.71v2.06c4.01-.91 7-4.49 7-8.77s-2.99-7.86-7-8.77z',
  ),
  chevronDown(
    'chevronDown',
    'Collapse Panel',
    'M7.41 8.59L12 13.17l4.59-4.58L18 10l-6 6-6-6 1.41-1.41z',
  ),
  chevronUp(
    'chevronUp',
    'Expand Panel',
    'M7.41 15.41L12 10.83l4.59 4.58L18 14l-6-6-6 6 1.41 1.41z',
  ),
  monitor(
    'monitor',
    'Display & Viewport',
    'M21 2H3c-1.1 0-2 .9-2 2v12c0 1.1.9 2 2 2h7v2H8v2h8v-2h-2v-2h7c1.1 0 2-.9 2-2V4c0-1.1-.9-2-2-2zm0 14H3V4h18v12z',
  ),
  scissors(
    'scissors',
    'Split Clip',
    'M9.64 7.64c.23-.5.36-1.05.36-1.64 0-2.21-1.79-4-4-4S2 3.79 2 6s1.79 4 4 4c.59 0 1.14-.13 1.64-.36L10 12l-2.36 2.36C7.14 14.13 6.59 14 6 14c-2.21 0-4 1.79-4 4s1.79 4 4 4 4-1.79 4-4c0-.59-.13-1.14-.36-1.64L12 14l7 7h3v-1L9.64 7.64zM6 8c-1.1 0-2-.89-2-2s.9-2 2-2 2 .89 2 2-.9 2-2 2zm0 12c-1.1 0-2-.89-2-2s.9-2 2-2 2 .89 2 2-.9 2-2 2zm6-7.5c-.28 0-.5-.22-.5-.5s.22-.5.5-.5.5.22.5.5-.22.5-.5.5zM19 3l-6 6 2 2 7-7V3h-3z',
  ),
  copy(
    'copy',
    'Duplicate Clip',
    'M16 1H4c-1.1 0-2 .9-2 2v14h2V3h12V1zm3 4H8c-1.1 0-2 .9-2 2v14c0 1.1.9 2 2 2h11c1.1 0 2-.9 2-2V7c0-1.1-.9-2-2-2zm0 16H8V7h11v14z',
  ),
  bezierCurve(
    'bezierCurve',
    'Automation Curve',
    'M3 17a2 2 0 104 0 2 2 0 00-4 0zm14-10a2 2 0 104 0 2 2 0 00-4 0zM6.5 16C9 9.5 15 14.5 17.5 8l1.8.8C16.2 16.5 10.2 11.5 8.3 16.8L6.5 16z',
  ),
  zoomIn(
    'zoomIn',
    'Zoom In',
    'M15.5 14h-.79l-.28-.27A6.47 6.47 0 0016 9.5 6.5 6.5 0 109.5 16c1.61 0 3.09-.59 4.23-1.57l.27.28v.79l5 4.99L20.49 19l-4.99-5zm-6 0C7.01 14 5 11.99 5 9.5S7.01 5 9.5 5 14 7.01 14 9.5 11.99 14 9.5 14zm.5-7H9v2H7v1h2v2h1v-2h2V9h-2V7z',
  ),
  zoomOut(
    'zoomOut',
    'Zoom Out',
    'M15.5 14h-.79l-.28-.27A6.47 6.47 0 0016 9.5 6.5 6.5 0 109.5 16c1.61 0 3.09-.59 4.23-1.57l.27.28v.79l5 4.99L20.49 19l-4.99-5zm-6 0C7.01 14 5 11.99 5 9.5S7.01 5 9.5 5 14 7.01 14 9.5 11.99 14 9.5 14zM7 9h5v1H7V9z',
  ),
  gitFork(
    'gitFork',
    'Fork Revision',
    'M6 3a3 3 0 100 6 3 3 0 000-6zm0 4.2a1.2 1.2 0 110-2.4 1.2 1.2 0 010 2.4zM18 3a3 3 0 100 6 3 3 0 000-6zm0 4.2a1.2 1.2 0 110-2.4 1.2 1.2 0 010 2.4zM12 15a3 3 0 100 6 3 3 0 000-6zm0 4.2a1.2 1.2 0 110-2.4 1.2 1.2 0 010 2.4zM5 9v2a3 3 0 003 3h3v1h2v-1h3a3 3 0 003-3V9h-2v2a1 1 0 01-1 1H8a1 1 0 01-1-1V9H5z',
  ),
  chatBubble(
    'chatBubble',
    'Comment Thread',
    'M20 2H4c-1.1 0-2 .9-2 2v18l4-4h14c1.1 0 2-.9 2-2V4c0-1.1-.9-2-2-2zm0 14H5.17L4 17.17V4h16v12z',
  ),
  userShield(
    'userShield',
    'Session Role',
    'M12 2L4 5v6.09c0 5.05 3.41 9.76 8 10.91 4.59-1.15 8-5.86 8-10.91V5l-8-3zm0 4.5a2.5 2.5 0 110 5 2.5 2.5 0 010-5zm5 9.5H7v-1.25c0-1.66 3.33-2.5 5-2.5s5 .84 5 2.5V16z',
  ),
  consoleSliders(
    'consoleSliders',
    'Console Strip Row',
    'M7 3h2v10H7V3zm-2 11h6v3H5v-3zm2 4h2v3H7v-3zm8-15h2v5h-2V3zm-2 6h6v3h-6V9zm2 4h2v8h-2v-8z',
  ),
  check(
    'check',
    'Check',
    'M9 16.17L4.83 12l-1.42 1.41L9 19 21 7l-1.41-1.41L9 16.17z',
  ),
  tonaScriptLogo(
    'tonaScriptLogo',
    'Tona Brand Emblem',
    'M5 7C3.8 7 3.2 7.6 3.2 8.8v2c0 .8-.5 1.3-1.2 1.5.7.2 1.2.7 1.2 1.5v2c0 1.2.6 1.8 1.8 1.8v-1.4c-.4 0-.6-.2-.6-.6v-1.8c0-.9-.4-1.5-1.1-1.8.7-.3 1.1-.9 1.1-1.8V9c0-.4.2-.6.6-.6V7zm14 0v1.4c.4 0 .6.2.6.6v1.8c0 .9.4 1.5 1.1 1.8-.7.3-1.1.9-1.1 1.8v1.8c0 .4-.2.6-.6.6V18c1.2 0 1.8-.6 1.8-1.8v-2c0-.8.5-1.3 1.2-1.5-.7-.2-1.2-.7-1.2-1.5v-2C20.8 7.6 20.2 7 19 7zm-13.2 2h2.4l2.4 7.2L15 5.6l2.1 5.4h1.7v2h-2.9l-1-2.8-3.4 10.2-3.4-9.4H5.8V9z',
  ),
  metronome(
    'metronome',
    'Metronome Click',
    'M12 2L5.5 20h13L12 2zm0 4.8l3.6 10.2H8.4L12 6.8zM17.8 6.2l-4.9 7.8 1.7 1.1 4.9-7.8-1.7-1.1z',
  ),
  magnet(
    'magnet',
    'Magnetic Grid Snap',
    'M4 4v7a8 8 0 0016 0V4h-4v7a4 4 0 01-8 0V4H4zm0 2h4v2H4V6zm12 0h4v2h-4V6z',
  ),
  sidebarLeft(
    'sidebarLeft',
    'Toggle Browser Sidebar',
    'M3 4a2 2 0 012-2h14a2 2 0 012 2v16a2 2 0 01-2 2H5a2 2 0 01-2-2V4zm6 0v16h10V4H9zM5 6h2v2H5V6zm0 4h2v2H5v-2zm0 4h2v2H5v-2z',
  ),
  sidebarRight(
    'sidebarRight',
    'Toggle Right Dock',
    'M3 4a2 2 0 012-2h14a2 2 0 012 2v16a2 2 0 01-2 2H5a2 2 0 01-2-2V4zm2 0v16h10V4H5zm12 2h2v2h-2V6zm0 4h2v2h-2v-2zm0 4h2v2h-2v-2z',
  ),
  bottomDock(
    'bottomDock',
    'Toggle Bottom Editor Dock',
    'M3 4a2 2 0 012-2h14a2 2 0 012 2v16a2 2 0 01-2 2H5a2 2 0 01-2-2V4zm2 0v10h14V4H5zm0 12v4h14v-4H5z',
  ),
  folderPresets(
    'folderPresets',
    'Factory Presets',
    'M10 4H4c-1.1 0-2 .9-2 2v12c0 1.1.9 2 2 2h16c1.1 0 2-.9 2-2V8c0-1.1-.9-2-2-2h-8l-2-2zm4 6v5.5a2.5 2.5 0 11-2-2.45V9h4v2h-2z',
  ),
  undo(
    'undo',
    'Undo',
    'M12.5 8c-2.65 0-5.05.99-6.9 2.6L2 7v9h9l-3.62-3.62c1.39-1.16 3.16-1.88 5.12-1.88 3.54 0 6.55 2.31 7.6 5.5l2.37-.78C21.08 11.03 17.15 8 12.5 8z',
  ),
  redo(
    'redo',
    'Redo',
    'M18.4 10.6C16.55 8.99 14.15 8 11.5 8c-4.65 0-8.58 3.03-9.96 7.22L3.9 16a8.002 8.002 0 017.6-5.5c1.95 0 3.73.72 5.12 1.88L13 16h9V7l-3.6 3.6z',
  ),
  repeatLoop(
    'repeatLoop',
    'Loop Region',
    'M7 7h10v3l4-4-4-4v3H5v6h2V7zm10 10H7v-3l-4 4 4 4v-3h12v-6h-2v4z',
  ),
  recordDot(
    'recordDot',
    'Record',
    'M12 6a6 6 0 100 12 6 6 0 000-12zm0-4a10 10 0 110 20 10 10 0 010-20z',
  ),
  followPlayhead(
    'followPlayhead',
    'Follow Playhead',
    'M4 11h9.17l-3.59-3.59L11 6l6 6-6 6-1.41-1.41L13.17 13H4v-2zm14-6h2v14h-2V5z',
  ),
  fitScreen(
    'fitScreen',
    'Fit Arrangement',
    'M4 9H2V4a2 2 0 012-2h5v2H4v5zm16-7h-5v2h5v5h2V4a2 2 0 00-2-2zM4 15H2v5a2 2 0 002 2h5v-2H4v-5zm16 5h-5v2h5a2 2 0 002-2v-5h-2v5z',
  ),
  pointerCursor(
    'pointerCursor',
    'Select Tool',
    'M7 2l12 11.2-5.8.5 3.3 7.3-2.2 1-3.2-7.4L7 18.5V2z',
  ),
  drawPencil(
    'drawPencil',
    'Draw Tool',
    'M3 17.25V21h3.75L17.81 9.94l-3.75-3.75L3 17.25zM20.71 7.04a.996.996 0 000-1.41l-2.34-2.34a.996.996 0 00-1.41 0l-1.83 1.83 3.75 3.75 1.83-1.83z',
  ),
  muteSpeaker(
    'muteSpeaker',
    'Mute Track',
    'M16.5 12A4.5 4.5 0 0014 7.97v2.21l2.45 2.45c.03-.2.05-.41.05-.63zm2.5 0c0 .94-.2 1.82-.54 2.64l1.51 1.51A8.796 8.796 0 0021 12c0-4.28-2.99-7.86-7-8.77v2.06c2.89.86 5 3.54 5 6.71zM4.27 3L3 4.27 7.73 9H3v6h4l5 5v-6.73l4.25 4.25c-.67.52-1.42.93-2.25 1.18v2.06a8.99 8.99 0 003.69-1.81L19.73 21 21 19.73l-9-9L4.27 3zM12 4L9.91 6.09 12 8.18V4z',
  ),
  shareNodes(
    'shareNodes',
    'Share Session Link',
    'M18 16.08c-.76 0-1.44.3-1.96.77L8.91 12.7c.05-.23.09-.46.09-.7s-.04-.47-.09-.7l7.05-4.11c.54.5 1.25.81 2.04.81 1.66 0 3-1.34 3-3s-1.34-3-3-3-3 1.34-3 3c0 .24.04.47.09.7L8.04 9.81C7.5 9.31 6.79 9 6 9c-1.66 0-3 1.34-3 3s1.34 3 3 3c.79 0 1.5-.31 2.04-.81l7.12 4.16c-.05.21-.08.43-.08.65 0 1.61 1.31 2.92 2.92 2.92s2.92-1.31 2.92-2.92-1.31-2.92-2.92-2.92z',
  ),
  sendArrow(
    'sendArrow',
    'Send Prompt',
    'M2.01 21L23 12 2.01 3 2 10l15 2-15 2z',
  ),
  trash(
    'trash',
    'Delete',
    'M6 19c0 1.1.9 2 2 2h8c1.1 0 2-.9 2-2V7H6v12zM19 4h-3.5l-1-1h-5l-1 1H5v2h14V4z',
  ),
  power(
    'power',
    'Bypass Toggle',
    'M13 3h-2v10h2V3zm4.83 2.17l-1.42 1.42A6.92 6.92 0 0119 12c0 3.87-3.13 7-7 7s-7-3.13-7-7c0-2.12.94-4.03 2.43-5.32L6 5.26A8.96 8.96 0 003 12c0 4.97 4.03 9 9 9s9-4.03 9-9c0-2.74-1.23-5.18-3.17-6.83z',
  ),
  chevronLeft(
    'chevronLeft',
    'Collapse Left',
    'M15.41 7.41L14 6l-6 6 6 6 1.41-1.41L10.83 12z',
  ),
  chevronRight(
    'chevronRight',
    'Expand Right',
    'M10 6L8.59 7.41 13.17 12l-4.58 4.59L10 18l6-6z',
  ),
  locate(
    'locate',
    'Current Line Scope',
    'M12 8c-2.21 0-4 1.79-4 4s1.79 4 4 4 4-1.79 4-4-1.79-4-4-4zm8.94 3A8.994 8.994 0 0013 3.06V1h-2v2.06A8.994 8.994 0 003.06 11H1v2h2.06A8.994 8.994 0 0011 20.94V23h2v-2.06A8.994 8.994 0 0020.94 13H23v-2h-2.06zM12 19c-3.87 0-7-3.13-7-7s3.13-7 7-7 7 3.13 7 7-3.13 7-7 7z',
  ),
  layers(
    'layers',
    'All Parameters Scope',
    'M11.99 18.54l-7.37-5.73L3 14.07l9 7 9-7-1.63-1.27-7.38 5.74zM12 16l7.36-5.73L21 9l-9-7-9 7 1.63 1.27L12 16z',
  ),
  remove('remove', 'Remove / Decrement', 'M19 13H5v-2h14v2z'),
  formatCode(
    'formatCode',
    'Format Script',
    'M3 21h18v-2H3v2zm0-4h18v-2H3v2zm0-4h18v-2H3v2zm0-4h18V7H3v2zm0-6v2h18V3H3z',
  ),
  send('send', 'Send Prompt', 'M2.01 21L23 12 2.01 3 2 10l15 2-15 2z'),
  cloudOff(
    'cloudOff',
    'Offline Storage',
    'M19.35 10.04A7.49 7.49 0 0012 4c-1.48 0-2.85.43-4.01 1.17l1.46 1.46A5.499 5.499 0 0117.5 11H19c1.66 0 3 1.34 3 3 0 1.13-.64 2.11-1.56 2.62l1.45 1.45C23.16 17.16 24 15.68 24 14c0-2.64-2.05-4.78-4.65-4.96zM3 5.27l2.75 2.74C2.56 8.15 0 10.77 0 14c0 3.31 2.69 6 6 6h11.73l2 2L21 20.73 4.27 4 3 5.27zM7.73 10l8 8H6c-2.21 0-4-1.79-4-4s1.79-4 4-4h1.73z',
  ),
  download(
    'download',
    'Download / Export',
    'M19 9h-4V3H9v6H5l7 7 7-7zM5 18v2h14v-2H5z',
  ),
  sync(
    'sync',
    'Synchronize',
    'M12 4V1L8 5l4 4V6c3.31 0 6 2.69 6 6 0 1.01-.25 1.97-.7 2.8l1.46 1.46A7.93 7.93 0 0020 12c0-4.42-3.58-8-8-8zm0 14c-3.31 0-6-2.69-6-6 0-1.01.25-1.97.7-2.8L5.24 7.74A7.93 7.93 0 004 12c0 4.42 3.58 8 8 8v3l4-4-4-4v3z',
  ),
  fullscreen(
    'fullscreen',
    'Enter Fullscreen',
    'M7 14H5v5h5v-2H7v-3zm-2-4h2V7h3V5H5v5zm12 7h-3v2h5v-5h-2v3zM14 5v2h3v3h2V5h-5z',
  ),
  fullscreenExit(
    'fullscreenExit',
    'Exit Fullscreen',
    'M5 16h3v3h2v-5H5v2zm3-8H5v2h5V5H8v3zm6 11h2v-3h3v-2h-5v5zm2-11V5h-2v5h5V8h-3z',
  ),
  openInNew(
    'openInNew',
    'Pop Out Floating Window',
    'M19 19H5V5h7V3H5a2 2 0 00-2 2v14a2 2 0 002 2h14c1.1 0 2-.9 2-2v-7h-2v7zM14 3v2h3.59l-9.83 9.83 1.41 1.41L19 6.41V10h2V3h-7z',
  ),
  edit(
    'edit',
    'Edit / Rebind',
    'M3 17.25V21h3.75L17.81 9.94l-3.75-3.75L3 17.25zM20.71 7.04a.996.996 0 000-1.41l-2.34-2.34a.996.996 0 00-1.41 0l-1.83 1.83 3.75 3.75 1.83-1.83z',
  ),
  altRoute(
    'altRoute',
    'Sidechain Routing',
    'M9.78 11.16l-1.42 1.42a6.883 6.883 0 01-1.36-2.58H9l-3-3-3 3h2.02c.24 1.63.99 3.13 2.16 4.29l1.82 1.83V21h2v-5.72l-1.22-1.22zM18 4l-3 3h2.02a6.98 6.98 0 01-2.16 4.29L11 15.15V21h2v-5.02l3.29-3.29A8.96 8.96 0 0019.02 7H21l-3-3z',
  ),
  archive(
    'archive',
    'Bundle Archive',
    'M20.54 5.23l-1.39-1.68C18.88 3.21 18.47 3 18 3H6c-.47 0-.88.21-1.16.55L3.46 5.23C3.17 5.57 3 6.02 3 6.5V19c0 1.1.9 2 2 2h14c1.1 0 2-.9 2-2V6.5c0-.48-.17-.93-.46-1.27zM12 17.5L6.5 12H10v-2h4v2h3.5L12 17.5zM5.12 5l.81-1h12l.94 1H5.12z',
  ),
  hourglass(
    'hourglass',
    'Queued Launch',
    'M6 2v6h.01L6 8.01 10 12l-4 4 .01.01H6V22h12v-5.99h-.01L18 16l-4-4 4-3.99-.01-.01H18V2H6zm10 14.5V20H8v-3.5l4-4 4 4zm-4-5l-4-4V4h8v3.5l-4 4z',
  ),
  subdirectoryArrowRight(
    'subdirectoryArrowRight',
    'Follow Action',
    'M19 15l-6 6-1.42-1.42L15.17 16H4V4h2v10h9.17l-3.59-3.58L13 9l6 6z',
  ),
  fxStutter(
    'fxStutter',
    'Stutter Repeat',
    'M4 5h2v14H4V5zm4 2h2v10H8V7zm4-2h2v14h-2V5zm4 3h2v8h-2V8zm4-3h2v14h-2V5z',
  ),
  fxTapeStop(
    'fxTapeStop',
    'Tape Stop Brake',
    'M12 2a10 10 0 100 20 10 10 0 000-20zm0 18a8 8 0 110-16 8 8 0 010 16zm0-11a3 3 0 100 6 3 3 0 000-6zm5 8h-3l2-3h1v3z',
  ),
  fxSpinUp(
    'fxSpinUp',
    'Spin Up Riser',
    'M16 6l2.29 2.29-4.88 4.88-4-4L2 16.59 3.41 18l6-6 4 4 6.3-6.29L22 12V6h-6z',
  ),
  fxFilterLp(
    'fxFilterLp',
    'Lowpass Filter Sweep',
    'M3 7h8c3 0 5 2 6.5 6L20 19h-2.2l-2.1-5.2C14.6 11 13.2 9 11 9H3V7z',
  ),
  fxFilterHp(
    'fxFilterHp',
    'Highpass Filter Sweep',
    'M21 7h-8c-3 0-5 2-6.5 6L4 19h2.2l2.1-5.2C9.4 11 10.8 9 13 9h8V7z',
  ),
  fxSpaceWash(
    'fxSpaceWash',
    'Space Reverb Wash',
    'M12 4a8 8 0 00-8 8h2a6 6 0 0112 0h2a8 8 0 00-8-8zm0 4a4 4 0 00-4 4h2a2 2 0 014 0h2a4 4 0 00-4-4zm-8 8c2 2 5 3 8 3s6-1 8-3l-1.4-1.4C17 17.2 14.6 18 12 18s-5-.8-6.6-2.4L4 16z',
  ),
  fxFreeze(
    'fxFreeze',
    'Spectral Freeze',
    'M11 2h2v4.17l2.59-2.58L17 5l-4 4v2h2l4-4 1.41 1.41L17.83 11H22v2h-4.17l2.58 2.59L19 17l-4-4h-2v2l4 4-1.41 1.41L13 17.83V22h-2v-4.17l-2.59 2.58L7 19l4-4v-2H9l-4 4-1.41-1.41L6.17 13H2v-2h4.17L3.59 8.41 5 7l4 4h2V9L7 5l1.41-1.41L11 6.17V2z',
  ),
  fxBitCrush(
    'fxBitCrush',
    'BitCrush Lo-Fi',
    'M3 17h4v-4h4V9h4V5h6v2h-4v4h-4v4H9v4H3v-2z',
  ),
  fxGate(
    'fxGate',
    'Rhythmic Trance Gate',
    'M2 17h3V7h4v10h3V7h4v10h3V7h3v2h-1v10h-7V9h-1v10H6V9H5v10H2v-2z',
  ),
  fxSubDrop(
    'fxSubDrop',
    'Sub Boom Drop',
    'M16 18l2.29-2.29-4.88-4.88-4 4L2 7.41 3.41 6l6 6 4-4 6.3 6.29L22 12v6h-6z',
  ),
  wordWrap(
    'wordWrap',
    'Toggle Word Wrap',
    'M4 19h6v-2H4v2zM20 5H4v2h16V5zm-3 6H4v2h13.25c1.1 0 2 .9 2 2s-.9 2-2 2H15v-2l-3 3 3 3v-2h2c2.21 0 4-1.79 4-4s-1.79-4-4-4z',
  ),
  waveSaw(
    'waveSaw',
    'Sawtooth Oscillator',
    'M2 17L12 7v10L22 7v2.8L10 21V11L2 19v-2z',
  ),
  waveSine(
    'waveSine',
    'Sine Oscillator',
    'M2 12c2-6 5-6 7 0l3 6c2 4 5 4 7 0l3-6h-2l-2 4c-1 2-3 2-4 0l-3-6c-2-6-6-6-8 0l-1 2z',
  ),
  waveSquare(
    'waveSquare',
    'Square Oscillator',
    'M2 17V7h10v10h8V7h2v12H10V9H4v8H2z',
  ),
  waveTriangle(
    'waveTriangle',
    'Triangle Oscillator',
    'M2 12l5-6 10 12 5-6-1.5-1.3L17 15 7 3 2 9v3z',
  ),
  drumKick(
    'drumKick',
    'Kick Drum',
    'M12 2a10 10 0 100 20 10 10 0 000-20zm0 17.5a7.5 7.5 0 110-15 7.5 7.5 0 010 15zm0-12a4.5 4.5 0 100 9 4.5 4.5 0 000-9zm0 6.5a2 2 0 110-4 2 2 0 010 4z',
  ),
  drumSnare(
    'drumSnare',
    'Snare Drum',
    'M4 3l7 6-1.3 1.3L2.7 4.3 4 3zm16 0l1.3 1.3-7 6L13 9l7-6zM3 11c0-1.7 4-3 9-3s9 1.3 9 3v6c0 1.7-4 3-9 3s-9-1.3-9-3v-6zm2 2.2v3.3c0 .8 3.1 1.5 7 1.5s7-.7 7-1.5v-3.3c-1.8.8-4.3 1.3-7 1.3s-5.2-.5-7-1.3z',
  ),
  drumHat(
    'drumHat',
    'Hi-Hat Cymbal',
    'M11 2h2v5.2c3.8.4 7.2 1.6 9 3.3H2c1.8-1.7 5.2-2.9 9-3.3V2zm-9 11h20c-1.8 1.7-5.2 2.9-9 3.3V22h-2v-5.7c-3.8-.4-7.2-1.6-9-3.3z',
  ),
  drumClap(
    'drumClap',
    'Hand Clap',
    'M12 1.5l1.4 3.6 3.8-.8-2.2 3.2 3.2 2.2-3.6 1.4.8 3.8-3.4-1.8-3.4 1.8.8-3.8-3.6-1.4 3.2-2.2-2.2-3.2 3.8.8L12 1.5zM6.5 14l4.5 3.5V22H8l-3.5-5 2-3zm11 0l2 3L16 22h-3v-4.5L17.5 14z',
  ),
  drum(
    'drum',
    'Percussion Drum',
    'M4 7.5C4 5.6 7.6 4 12 4s8 1.6 8 3.5v8c0 1.9-3.6 3.5-8 3.5s-8-1.6-8-3.5v-8zm2 2.8v4.7c0 .9 2.7 1.7 6 1.7s6-.8 6-1.7v-4.7c-1.5.8-3.6 1.2-6 1.2s-4.5-.4-6-1.2zM5 19h2v3H5v-3zm12 0h2v3h-2v-3z',
  ),
  mic(
    'mic',
    'Vocal Microphone',
    'M12 14c1.66 0 3-1.34 3-3V5c0-1.66-1.34-3-3-3S9 3.34 9 5v6c0 1.66 1.34 3 3 3zm5.3-3c0 3-2.54 5.1-5.3 5.1S6.7 14 6.7 11H5c0 3.41 2.72 6.23 6 6.72V21h2v-3.28c3.28-.49 6-3.31 6-6.72h-1.7zM2 9h2v4H2V9zm18 0h2v4h-2V9z',
  ),
  volumeOff(
    'volumeOff',
    'Mute Audio',
    'M16.5 12c0-1.77-1.02-3.29-2.5-4.03v2.21l2.45 2.45c.03-.2.05-.41.05-.63zm2.5 0c0 .94-.2 1.82-.54 2.64l1.51 1.51C20.63 14.91 21 13.5 21 12c0-4.28-2.99-7.86-7-8.77v2.06c2.89.86 5 3.54 5 6.71zM4.27 3L3 4.27 7.73 9H3v6h4l5 5v-6.73l4.25 4.25c-.67.52-1.42.93-2.25 1.18v2.06c1.38-.31 2.63-.95 3.69-1.81L19.73 21 21 19.73l-9-9L4.27 3zM12 4L9.91 6.09 12 8.18V4z',
  ),
  dice('dice', 'Randomize Seed', _kSvgDicePath),
  cameraSnap('cameraSnap', 'Capture Preset Snapshot', _kSvgCameraSnapPath),
  curveSmooth('curveSmooth', 'Smooth Cubic Curve', _kSvgCurveSmoothPath),
  curveLinear('curveLinear', 'Linear Ramp Curve', _kSvgCurveLinearPath),
  curveExp('curveExp', 'Exponential Curve', _kSvgCurveExpPath),
  curveLog('curveLog', 'Logarithmic Curve', _kSvgCurveLogPath),
  curveStep('curveStep', 'Step Hold Curve', _kSvgCurveStepPath),
  euclidRing('euclidRing', 'Euclidean Rhythm Ring', _kSvgEuclidRingPath),
  phaseInvert('phaseInvert', 'Invert Polarity', _kSvgPhaseInvertPath),
  countIn('countIn', 'Count-In', _kSvgCountInPath),
  autoPunch('autoPunch', 'Auto-Punch', _kSvgAutoPunchPath),
  swapHoriz('swapHoriz', 'Swap Device', _kSvgSwapHorizPath),
  rowShrink('rowShrink', 'Compact Track Height', _kSvgRowShrinkPath),
  rowExpand('rowExpand', 'Expand Track Height', _kSvgRowExpandPath),
  moreHoriz('moreHoriz', 'More Actions', _kSvgMoreHorizPath),
  minimap('minimap', 'Overview Map', _kSvgMinimapPath),
  waveMorph('waveMorph', 'Morph Scene', _kSvgWaveMorphPath),
  ghostNotes('ghostNotes', 'Ghost Notes', _kSvgGhostNotesPath),
  paintBrush('paintBrush', 'Brush Tool', _kSvgPaintBrushPath),
  chordTriad('chordTriad', 'Chord Stamp', _kSvgChordTriadPath),
  legatoSlur('legatoSlur', 'Legato & Glide', _kSvgLegatoSlurPath),
  pin(
    'pin',
    'Pin FX Chain',
    'M16 12V4h1V2H7v2h1v8l-2 2v2h5.2v6h1.6v-6H18v-2l-2-2z',
  );

  static const TonaIcon snapshot = TonaIcon.cameraSnap;

  const TonaIcon(this.nameId, this.semanticLabel, this.svgPath);

  final String nameId;
  final String semanticLabel;
  final String svgPath;

  /// Returns the cached base 24x24 [ui.Path] representation of this icon.
  ui.Path get basePath =>
      _cachedPaths.putIfAbsent(this, () => _TonaSvgParser.parse(svgPath));

  static final Map<TonaIcon, ui.Path> _cachedPaths = <TonaIcon, ui.Path>{};
}

bool _isIconLightMode(BuildContext context) {
  final StudioThemeScope? scope = StudioThemeScope.maybeOf(context);
  if (scope == null) return false;
  final StudioThemeData? mgrTheme = scope.themeManager?.theme;
  final StudioThemeData scopedTheme = scope.theme;
  final StudioThemeData theme =
      (mgrTheme != null &&
              (mgrTheme.mode == StudioThemeMode.abletonLight ||
                  mgrTheme.background.computeLuminance() > 0.45 ||
                  scopedTheme.background.computeLuminance() <= 0.45))
          ? mgrTheme
          : scopedTheme;
  return theme.mode == StudioThemeMode.abletonLight ||
      theme.background.computeLuminance() > 0.45;
}

typedef _TonaSvgIconPainter = TonaSvgIconPainter;
typedef _TonaBrandMarkPainter = TonaBrandMarkPainter;

/// Standalone, high-performance SVG vector icon widget.
class TonaSvgIcon extends StatelessWidget {
  const TonaSvgIcon(
    this.icon, {
    super.key,
    this.size = 18.0,
    this.color,
    this.semanticLabel,
    bool? excludeSemantics,
    this.onReset,
  }) : excludeSemantics = excludeSemantics ?? (semanticLabel == null);

  final TonaIcon icon;
  final double size;
  final Color? color;
  final String? semanticLabel;
  final bool excludeSemantics;
  final VoidCallback? onReset;

  @override
  Widget build(BuildContext context) {
    final StudioThemeManager? themeManager =
        StudioThemeScope.maybeOf(context)?.themeManager;
    if (themeManager != null) {
      return ListenableBuilder(
        listenable: themeManager,
        builder: (BuildContext ctx, Widget? _) => _buildIcon(ctx),
      );
    }
    return _buildIcon(context);
  }

  Widget _buildIcon(BuildContext context) {
    final bool isLightMode = _isIconLightMode(context);
    final Color rawColor =
        color ??
        IconTheme.of(context).color ??
        (isLightMode ? const Color(0xFF0F172A) : Colors.white);
    final Widget canvas = CustomPaint(
      size: Size(size, size),
      painter: _TonaSvgIconPainter(
        path: icon.basePath,
        color: rawColor,
        isLightMode: isLightMode,
      ),
    );
    final Widget painted =
        excludeSemantics
            ? ExcludeSemantics(child: canvas)
            : Semantics(
              label: semanticLabel ?? icon.semanticLabel,
              textDirection: TextDirection.ltr,
              child: canvas,
            );
    if (onReset != null) {
      return GestureDetector(
        behavior: HitTestBehavior.opaque,
        onDoubleTap: onReset,
        child: painted,
      );
    }
    return painted;
  }
}

class TonaSvgIconPainter extends CustomPainter {
  const TonaSvgIconPainter({
    required this.path,
    required this.color,
    this.isLightMode = false,
  });

  final ui.Path path;
  final Color color;
  final bool isLightMode;

  Color get effectiveColor =>
      isLightMode && color.computeLuminance() > 0.35
          ? (Color.lerp(color, const Color(0xFF0F172A), 0.38) ?? color)
          : color;

  @override
  void paint(Canvas canvas, Size size) {
    final scale = size.width / 24.0;
    final resolvedColor = effectiveColor;
    canvas.save();
    canvas.scale(scale, scale);
    final paint =
        Paint()
          ..color = resolvedColor
          ..style = PaintingStyle.fill
          ..isAntiAlias = true;
    canvas.drawPath(path, paint);
    canvas.restore();
  }

  @override
  bool shouldRepaint(covariant TonaSvgIconPainter oldDelegate) =>
      color != oldDelegate.color ||
      path != oldDelegate.path ||
      oldDelegate.isLightMode != isLightMode;
}

/// Animated SVG vector icon that plays a finite harmonic spring-pulse & tilt animation
/// when [active] toggles or [pulseTrigger] changes (safe for `pumpAndSettle()`).
class TonaAnimatedSvgIcon extends StatefulWidget {
  const TonaAnimatedSvgIcon(
    this.icon, {
    super.key,
    this.size = 18.0,
    this.color,
    this.active = false,
    this.pulseTrigger = 0,
    this.semanticLabel,
    this.excludeSemantics,
    this.onReset,
  });

  final TonaIcon icon;
  final double size;
  final Color? color;
  final bool active;
  final int pulseTrigger;
  final String? semanticLabel;
  final bool? excludeSemantics;
  final VoidCallback? onReset;

  @override
  State<TonaAnimatedSvgIcon> createState() => _TonaAnimatedSvgIconState();
}

class _TonaAnimatedSvgIconState extends State<TonaAnimatedSvgIcon>
    with SingleTickerProviderStateMixin {
  late final AnimationController _ctrl;

  @override
  void initState() {
    super.initState();
    _ctrl = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 420),
    );
    if (widget.active) {
      _ctrl.forward(from: 0.0);
    }
  }

  @override
  void didUpdateWidget(covariant TonaAnimatedSvgIcon oldWidget) {
    super.didUpdateWidget(oldWidget);
    if ((widget.active && !oldWidget.active) ||
        widget.pulseTrigger != oldWidget.pulseTrigger ||
        widget.icon != oldWidget.icon) {
      _ctrl.forward(from: 0.0);
    }
  }

  @override
  void dispose() {
    _ctrl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final StudioThemeManager? themeManager =
        StudioThemeScope.maybeOf(context)?.themeManager;
    if (themeManager != null) {
      return ListenableBuilder(
        listenable: themeManager,
        builder: (BuildContext ctx, Widget? _) => _buildAnimated(ctx),
      );
    }
    return _buildAnimated(context);
  }

  Widget _buildAnimated(BuildContext context) {
    final animated = AnimatedBuilder(
      animation: _ctrl,
      builder: (BuildContext context, Widget? child) {
        final t = _ctrl.value;
        final wave =
            t > 0.0 && t < 1.0 ? math.sin(t * math.pi * 2.0) * (1.0 - t) : 0.0;
        final scale = 1.0 + (widget.active ? 0.08 : 0.0) + 0.18 * wave.abs();
        final angle = 0.12 * wave;
        return Transform.rotate(
          angle: angle,
          child: Transform.scale(scale: scale, child: child),
        );
      },
      child: TonaSvgIcon(
        widget.icon,
        size: widget.size,
        color: widget.color,
        semanticLabel: widget.semanticLabel,
        excludeSemantics: widget.excludeSemantics,
      ),
    );
    if (widget.onReset != null) {
      return GestureDetector(
        behavior: HitTestBehavior.opaque,
        onDoubleTap: () {
          _ctrl.reset();
          widget.onReset?.call();
        },
        child: animated,
      );
    }
    return animated;
  }
}
