// 在 Fushi 的 Flutter 测试环境运行，使用应用自带的客户端解析本仓生成的宿主回复。
// 输入只有原创片段与锁定字体，不启动应用，不接触词典、数据库或个人书库。
import 'dart:convert';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter_test/flutter_test.dart';
import 'package:fushi/src/pages/implementations/dictionary_popup_html_builder.dart';
import 'package:fushi/src/reader/fushi_layout_runtime.dart';
import 'package:fushi_dictionary/fushi_dictionary.dart';
import 'package:fushi_layout/device_fonts.dart';
import 'package:fushi_layout/fushi_layout.dart';
import 'package:fushi_layout/preview_transport.dart';
import 'package:fushi_layout/session.dart';
import 'package:material_ui/material_ui.dart' show ColorScheme;

Future<FlSession> openSession({required bool interactive}) async {
  const root = String.fromEnvironment('FUSHI_LAYOUT_ROOT');
  if (root.isEmpty || !Directory(root).isAbsolute) {
    throw StateError('请将 FUSHI_LAYOUT_ROOT 设为 fushi-layout 工作树的绝对路径');
  }
  final target = Platform.environment['CARGO_TARGET_DIR'] ?? '$root/target';
  final name = Platform.isWindows ? 'fl_view_host.exe' : 'fl_view_host';
  final host = File('$target/release/examples/$name');
  if (!host.isAbsolute || !host.existsSync()) {
    throw StateError('请先在 fushi-layout 构建 release 的 fl_view_host');
  }
  FushiLayoutRuntime.setExecutableOverrideForTest(host.path);
  addTearDown(() => FushiLayoutRuntime.setExecutableOverrideForTest(null));
  final transport = await PreviewTransport.start(
    executable: FushiLayoutRuntime.resolveHostExecutable()!,
    deviceFonts: [
      for (final family in ['NotoSansJP', 'NotoNaskhArabic', 'NotoSerif'])
        FlDeviceFont(File('$root/conformance/fonts/files/$family.ttf')),
    ],
    read: (kind, key, limit) async {
      if (kind != 'font' || key != 'Ahem.ttf') return null;
      final font = File('$root/conformance/fonts/files/Ahem.ttf');
      if (await font.length() > limit) return null;
      return font.readAsBytes();
    },
    interactive: interactive,
  );
  final session = FlSession(transport);
  addTearDown(session.close);
  return session;
}

Future<void> checkPixels(ui.Image image, FlSettings view) async {
  expect(image.width, (view.size.width * view.dpr).round());
  expect(image.height, (view.size.height * view.dpr).round());
  final pixels = (await image.toByteData(format: ui.ImageByteFormat.rawRgba))!;
  final first = pixels.getUint32(0);
  var different = 0;
  for (var i = 0; i < pixels.lengthInBytes; i += 4) {
    if (pixels.getUint32(i) != first) different++;
  }
  expect(different, greaterThan(100), reason: '不能只返回空白底图');
}

String popupHtml(bool dark) => DictionaryPopupHtmlBuilder.build(
  result: DictionarySearchResult(
    searchTerm: '朝霧',
    entries: [
      DictionaryEntry(
        dictionaryName: '朝の言葉',
        word: '朝霧',
        reading: 'あさぎり',
        meaning: jsonEncode({
          'type': 'structured-content',
          'content': [
            {'tag': 'p', 'content': '川辺を白く包む霧。'},
          ],
        }),
      ),
      DictionaryEntry(
        dictionaryName: '山の散歩',
        word: '朝霧',
        reading: 'あさぎり',
        meaning:
            '<p>mist · ضباب · <ruby>川岸<rt>かわぎし</rt></ruby></p>'
            '<p><a href="entry://river">川を調べる</a></p>'
            '<p><a href="sound://morning.ogg">声を聴く</a></p>',
      ),
    ],
  ),
  colorScheme: dark ? const ColorScheme.dark() : const ColorScheme.light(),
  fontSizePx: 16,
  defaultLang: 'ja',
);

Future<FlRaster> follow(
  FlSession session,
  FlRaster source,
  String label,
  FlActionKind kind,
  String target,
) async {
  final link = source.semantics.singleWhere(
    (node) => node.role == 'link' && node.label == label,
  );
  final result = await session.activate(source.version, link.bounds.center);
  addTearDown(result.page.image.dispose);
  expect(result.action?.kind, kind);
  expect(result.action?.target, target);
  return result.page;
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  for (final dark in [false, true]) {
    test('应用查词弹窗经真实进程载入两种格式，查找、链接和音频请求可用（暗色 $dark）', () async {
      final session = await openSession(interactive: true);
      final view = FlSettings(
        size: const ui.Size(380, 600),
        dpr: 2,
        theme: dark ? 'dark' : 'light',
        pointers: const [FlPointer.fineHover],
        defaultLang: 'ja',
        hangingPunctuation: true,
        harmonizeFonts: true,
      );
      final loaded = await session.loadResilient(
        popupHtml(dark),
        view,
        scripts: true,
      );
      final first = loaded.page;
      addTearDown(first.image.dispose);
      expect(loaded.diagnostics.staticFallback, isFalse);
      expect(loaded.diagnostics.scriptErrors, 0);
      expect(loaded.diagnostics.permissionDenied, 0);
      expect(loaded.diagnostics.resourceErrors, 0);
      await checkPixels(first.image, view);
      for (final query in ['川辺', 'ضباب', '川岸']) {
        final mark = await session.search(first.version, query);
        expect(mark.matches, 1, reason: query);
        expect(mark.overlay.version, first.version);
      }
      final next = await follow(
        session,
        first,
        '川を調べる',
        FlActionKind.entry,
        'river',
      );
      await follow(session, next, '声を聴く', FlActionKind.sound, 'morning.ogg');
    });
  }

  const chapter = 'morning';
  test('嵌套裁剪的正文滚动到第二行后，应用绑定仍能点词、着色和恢复', () async {
    const html =
        '<!doctype html><style>'
        '@font-face{font-family:Probe;src:url(Ahem.ttf)}'
        'body{font:16px/24px Probe;margin:0}</style>'
        '<body><div style="overflow:hidden">A<br>B<br>C</div></body>';
    const view = FlSettings(size: ui.Size(80, 24));
    final session = await openSession(interactive: false);
    final page = await session.loadChapter(
      html,
      view,
      chapter: chapter,
      units: 3,
    );
    addTearDown(page.image.dispose);
    final moved = await session.scrollTo(page.version, const ui.Offset(0, 24));
    addTearDown(moved.image.dispose);
    expect(moved.offset.dy, 24);
    final hit = await session.hit(moved.version, const ui.Offset(8, 12));
    expect(hit.anchor?.unit, 1);
    expect(hit.anchor?.codePoint, 0x42);
    expect(hit.overlay.version, moved.version);
    final match = await session.search(moved.version, 'B');
    expect(match.matches, 1);
    final selection = await session.selectChapter(
      moved,
      origin: const ui.Offset(1, 12),
      focus: const ui.Offset(15, 12),
    );
    expect(selection?.text, 'B');
    expect(selection!.path.contains(const ui.Offset(8, 12)), isTrue);
    expect(selection.path.contains(const ui.Offset(8, -12)), isFalse);
    final restored = await session.pageForAnchor(moved.version, hit.anchor!);
    addTearDown(restored.image.dispose);
    expect(restored.selected!.anchor.toJson(), hit.anchor!.toJson());
  });
  final paragraphs = List.generate(
    18,
    (i) => '<p>第${i + 1}段。<ruby>朝霧<rt>あさぎり</rt></ruby>が晴れ、川の向こうに丘が見えた。</p>',
  ).join();
  final html =
      '<!doctype html><html lang="ja"><body>'
      '<div data-fushi-chrome>目次</div>$paragraphs</body></html>';
  for (final mode in ['horizontal-tb', 'vertical-rl']) {
    test('应用阅读器学习单位、原生翻页和冷启动书签（$mode）', () async {
      final view = FlSettings(
        size: const ui.Size(320, 288),
        fontSize: 20,
        dpr: 1.5,
        mode: mode,
        defaultLang: 'ja',
        hangingPunctuation: true,
      );
      final units = FushiLayoutRuntime.countHtmlStudyUnitsPerTextNode(html);
      expect(units, greaterThan(0));
      final session = await openSession(interactive: false);
      final raster = await session.loadChapter(
        html,
        view,
        chapter: chapter,
        units: units,
      );
      addTearDown(raster.image.dispose);
      expect(session.loadedStudyUnits, units);
      await checkPixels(raster.image, view);
      final first = await session.pageAt(raster.version, 0);
      addTearDown(first.image.dispose);
      expect(first.pages, greaterThan(1));
      final second = await session.pageAt(raster.version, 1);
      addTearDown(second.image.dispose);
      expect(second.semantics, isNotEmpty);
      expect(second.index, 1);
      final anchor = second.first!.anchor;
      expect(anchor.unit, greaterThan(first.first!.anchor.unit));
      final reopened = await openSession(interactive: false);
      final resized = view.copyWith(fontSize: 17, theme: 'sepia');
      final fresh = await reopened.loadChapter(
        html,
        resized,
        chapter: chapter,
        units: units,
      );
      addTearDown(fresh.image.dispose);
      final restored = await reopened.pageForBookmark(
        fresh.version,
        chapter: chapter,
        charOffset: anchor.unit,
        normCharOffset: 0,
      );
      addTearDown(restored.image.dispose);
      expect(restored.landing, FlBookmarkLanding.exact);
      expect(restored.selected!.anchor.toJson(), anchor.toJson());
      await checkPixels(restored.image, resized);
    });
  }
}
