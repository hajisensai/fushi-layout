// 实连随包适配器，检查 Flutter 组件最终合成的底图、搜索高亮、语义和点击。
// 不读取系统字体或用户文档。运行前按 native/README.md 准备锁定字体和原生库。
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart' show listEquals;
import 'package:flutter/rendering.dart' show RenderRepaintBoundary;
import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:fushi_layout/fushi_layout.dart';
import 'package:fushi_layout/native_transport.dart';
import 'package:fushi_layout/session.dart';

const _html = '''<!doctype html><html lang="zh" data-fl-flow="neutral">
<link rel="stylesheet" href="styles/body.css">
<body><p>车站</p><p><a href="entry://platform">站台</a></p></body></html>''';

Future<FlSession> _open() async {
  final font =
      await File('../../conformance/fonts/files/NotoSansSC.ttf').readAsBytes();
  final transport = await FlNativeTransport.start(
      interactive: true,
      libraryPath: Platform.environment['FL_DART_LIBRARY']!,
      assets: [
        FlNativeAsset(FlAssetKind.font, 'fonts/body.ttf', font),
        FlNativeAsset(FlAssetKind.stylesheet, 'styles/body.css', utf8.encode('''
@font-face { font-family: Book; src: url(../fonts/body.ttf) }
body { font: 20px/32px Book; margin: 8px }
p { margin: 0 }
''')),
      ]);
  return FlSession(transport);
}

Future<Uint8List> _pixels(ui.Image image) async {
  final data = (await image.toByteData(format: ui.ImageByteFormat.rawRgba))!;
  return data.buffer.asUint8List(data.offsetInBytes, data.lengthInBytes);
}

void main() {
  testWidgets('首个任务队列停止推进后，下一会话仍能从同一路径打开', (tester) async {
    final path = Platform.environment['FL_DART_LIBRARY']!;
    var ready = false;
    final start = FlNativeTransport.start(libraryPath: path)
        .then((transport) => transport.close())
        .whenComplete(() => ready = true);
    final clock = Stopwatch()..start();
    while (!ready) {
      if (clock.elapsed > const Duration(seconds: 15)) fail('首个会话未能完成');
      await tester.runAsync(
          () => Future<void>.delayed(const Duration(milliseconds: 10)));
      await tester.pump();
    }
    await start;

    // runAsync 执行时上面的模拟时钟暂停。不能经由首次调用方的微任务队列交付旧 Future。
    await tester.runAsync(() async {
      final next = await FlNativeTransport.start(libraryPath: path)
          .timeout(const Duration(seconds: 15));
      await next.close();
    });
  });

  testWidgets('原生排版切换横竖与三种主题后，真实画面、语义、查词命中保持一致', (tester) async {
    final session = (await tester.runAsync(_open))!;
    final key = GlobalKey();
    final handle = tester.ensureSemantics();
    const backgrounds = {
      'light': 0xffffffff,
      'dark': 0x121212ff,
      'sepia': 0xf4ecd8ff,
    };
    FlRaster? page;
    Future<Uint8List> capture(double dpr) async {
      final boundary =
          key.currentContext!.findRenderObject()! as RenderRepaintBoundary;
      return (await tester.runAsync(() async {
        final shot = await boundary.toImage(pixelRatio: dpr);
        try {
          return await _pixels(shot);
        } finally {
          shot.dispose();
        }
      }))!;
    }

    try {
      for (final mode in ['horizontal-tb', 'vertical-rl']) {
        for (final theme in backgrounds.keys) {
          final view = FlSettings(
              size: const Size(220, 160), dpr: 2, mode: mode, theme: theme);
          final old = page;
          final current = (await tester.runAsync(() => old == null
              ? session.loadInteractive(_html, view)
              : session.reflow(old.version, view)))!;
          page = current;
          final taps = <(FlVersion, Offset)>[];
          final links = <(FlVersion, String)>[];
          Widget scene([FlOverlay? overlay]) => Directionality(
              textDirection: TextDirection.ltr,
              child: Center(
                  child: RepaintBoundary(
                      key: key,
                      child: SizedBox.fromSize(
                          size: view.size,
                          child: FlView(
                              raster: current,
                              overlay: overlay,
                              onActivateLink: (v, path) => links.add((v, path)),
                              onTap: (v, p) => taps.add((v, p)))))));
          await tester.pumpWidget(scene());
          old?.image.dispose();
          final body = current.semantics.singleWhere((n) => n.label == '车站');
          final link = current.semantics.singleWhere((n) => n.role == 'link');
          expect(link.label, '站台');
          expect(
              body.bounds.width > body.bounds.height, mode == 'horizontal-tb');
          final reading = tester.semantics
              .simulatedAccessibilityTraversal()
              .where((n) => n.label.isNotEmpty);
          expect(reading.map((n) => n.label), ['车站', '站台']);
          expect(reading.last.flagsCollection.isLink, isTrue);
          final target = reading.last;
          expect(target.getSemanticsData().hasAction(ui.SemanticsAction.tap),
              isTrue);
          target.owner!.performAction(target.id, ui.SemanticsAction.tap);
          expect(links.single, (current.version, link.path));
          expect(taps, isEmpty);
          final original = await capture(view.dpr);
          final native = (await tester.runAsync(() => _pixels(current.image)))!;
          expect(listEquals(original, native), isTrue, reason: '$mode $theme');
          final pixels = ByteData.sublistView(original);
          final bg = backgrounds[theme]!;
          expect(pixels.getUint32(0), bg);
          final mark = (await tester
              .runAsync(() => session.search(current.version, '车站')))!;
          expect(mark.matches, 1);
          await tester.pumpWidget(scene(mark.overlay));
          final marked = ByteData.sublistView(await capture(view.dpr));
          int ink = 0, tinted = 0, outside = 0;
          for (var i = 0; i < pixels.lengthInBytes; i += 4) {
            final source = pixels.getUint32(i);
            final changed = source != marked.getUint32(i);
            if (!changed && source == bg) continue;
            final point = Offset((i ~/ 4 % current.image.width + .5) / view.dpr,
                (i ~/ 4 ~/ current.image.width + .5) / view.dpr);
            if (body.bounds.contains(point)) {
              if (source != bg) ink++;
              if (changed) tinted++;
            } else if (changed) {
              outside++;
            }
          }
          expect(ink, greaterThan(0), reason: '$mode $theme 正文应可见');
          expect(tinted, greaterThan(0), reason: '$mode $theme 搜索应高亮正文');
          expect(outside, 0, reason: '$mode $theme 不应给邻行染色');
          await tester.tapAt(
              tester.getTopLeft(find.byType(FlView)) + link.bounds.center);
          expect(taps.single, (current.version, link.bounds.center));
          final click = (await tester.runAsync(
              () => session.activate(taps.single.$1, taps.single.$2)))!;
          page = click.page;
          await tester.pumpWidget(const SizedBox.shrink());
          current.image.dispose();
          expect(click.action, (kind: FlActionKind.entry, target: 'platform'));
          expect(click.page.version.revision, current.version.revision + 1);
        }
      }
    } finally {
      await tester.pumpWidget(const SizedBox.shrink());
      page?.image.dispose();
      handle.dispose();
      await tester.runAsync(session.close);
    }
  });
}
