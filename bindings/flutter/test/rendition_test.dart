import 'dart:async';
import 'dart:ui';
import 'package:flutter_test/flutter_test.dart';
import 'package:fushi_layout/rendition.dart';
import 'package:fushi_layout/session.dart';
import 'package:fushi_layout/spine.dart';

const fixed = {'rendition:layout': 'pre-paginated'};
const wide = Size(800, 600), tall = Size(600, 800);

void main() {
  test('全局默认和逐项覆盖分开，同一资源可以出现多次', () {
    const metadata = {
      'rendition:flow': ' scrolled-doc ',
      'rendition:layout': 'reflowable'
    };
    expect(FlRendition.resolve().flow, FlEpubFlow.paginated);
    expect(
        FlRendition.resolve(metadata: metadata).flow, FlEpubFlow.scrolledDoc);
    final automatic = FlRendition.resolve(
        metadata: metadata,
        properties: 'rendition:flow-auto',
        fallback: FlEpubFlow.scrolledContinuous);
    expect(automatic.flow, FlEpubFlow.scrolledContinuous);
    final explicit = FlRendition.resolve(
        metadata: metadata,
        properties: 'rendition:flow-paginated rendition:flow-paginated',
        viewport: 'bad');
    expect(explicit.flow, FlEpubFlow.paginated);
    expect(explicit.viewport, isNull);
    expect(
        FlRendition.resolve(
                metadata: fixed,
                properties:
                    'rendition:layout-reflowable rendition:flow-scrolled-doc')
            .flow,
        FlEpubFlow.scrolledDoc);
    expect(() => FlRendition.resolve(fallback: FlEpubFlow.fixed),
        throwsArgumentError);
    expect(() => FlRendition.resolve(writingMode: 'rtl'), throwsArgumentError);
  });

  test('固定页忽略全部流向指令，按第一次声明取视口数字前缀，不能由书改设备倍率', () {
    final page = FlRendition.resolve(
        metadata: fixed,
        properties: 'rendition:flow-paginated rendition:flow-scrolled-doc',
        writingMode: 'vertical-lr',
        viewport:
            'minimum-scale=4, WIDTH = 800px, width=42; height=600 height=0');
    expect(page.flow, FlEpubFlow.fixed);
    expect(page.viewport, wide);
    final settings = page.settings(const FlSettings(dpr: 2));
    expect(settings.dpr, 2);
    expect(settings.mode, 'vertical-lr');
    expect(settings.size, wide);
    for (final v in [
      null,
      'width=1',
      'height=1',
      'width=-2 height=4',
      'width=NaN,height=5',
      'width=0,width=300,height=200',
      'width=device-size, height=1',
      'width=device-height, height=1',
      'width=,height=1'
    ]) {
      expect(() => FlRendition.resolve(metadata: fixed, viewport: v),
          throwsFormatException,
          reason: v);
    }
  });

  // EPUB RS 3.3：properties 对同一属性给出多个覆盖值时，必须只用第一个。
  test('同一属性的多个覆盖值只取书写顺序中的第一个', () {
    FlRendition of(String properties) => FlRendition.resolve(
        metadata: const {'rendition:flow': 'scrolled-continuous'},
        properties: properties,
        viewport: 'width=800,height=600');
    expect(of('rendition:flow-scrolled-doc rendition:flow-paginated').flow,
        FlEpubFlow.scrolledDoc);
    expect(of('rendition:flow-paginated rendition:flow-scrolled-doc').flow,
        FlEpubFlow.paginated);
    expect(
        of('rendition:layout-pre-paginated rendition:layout-reflowable').flow,
        FlEpubFlow.fixed);
    expect(
        of('rendition:layout-reflowable rendition:layout-pre-paginated').flow,
        FlEpubFlow.scrolledContinuous);
    expect(of('rendition:spread-none rendition:spread-both').spread,
        FlEpubSpread.none);
    expect(of('rendition:spread-both rendition:spread-none').spread,
        FlEpubSpread.both);
    expect(
        of('rendition:orientation-landscape rendition:orientation-portrait')
            .orientation,
        FlEpubOrientation.landscape);
  });

  // EPUB 3.3：device-width / device-height 是阅读器视口的 100%。
  test('device-width 与 device-height 由阅读器视口补足，另一轴保留作者数值', () {
    const base = FlSettings(size: Size(360, 640));
    for (final (viewport, size) in const [
      ('width=device-width, height=device-height', wide),
      ('WIDTH = Device-Width; height=1000', Size(800, 1000)),
      ('width=300 height=device-height', Size(300, 600)),
      ('width=device-width,height=device-height,width=5,height=5', wide),
    ]) {
      final page = FlRendition.resolve(metadata: fixed, viewport: viewport);
      expect(page.flow, FlEpubFlow.fixed, reason: viewport);
      expect(page.viewport, isNull, reason: viewport);
      expect(page.usesReaderViewport, isTrue, reason: viewport);
      expect(page.viewportIn(wide), size, reason: viewport);
      expect(page.settings(base, screen: wide).size, size, reason: viewport);
    }
    final page = FlRendition.resolve(
        metadata: fixed, viewport: 'width=device-width,height=50');
    expect(page.settings(base).size, const Size(360, 50));
    final author =
        FlRendition.resolve(metadata: fixed, viewport: 'width=9,height=8');
    expect(author.usesReaderViewport, isFalse);
    expect(author.viewportIn(wide), const Size(9, 8));
    final flow = FlRendition.resolve(viewport: 'width=device-width');
    expect(flow.usesReaderViewport, isFalse);
    expect(flow.viewportIn(wide), isNull);
    expect(flow.settings(base, screen: wide).size, base.size);
  });

  test('阅读器用实际视口而不是页面设置补足固定页尺寸', () async {
    final sizes = <Size>[];
    final reader = FlRenditionReader(
        spine: FlSpine([const FlSpineItem('a', 'EPUB/a.xhtml')]),
        source: (
          connect: (_) async => fail('载入已中断，不应该再连接'),
          load: (_, view) async {
            sizes.add(view.size);
            throw const FormatException('中断');
          }
        ),
        settings: const FlSettings(size: Size(360, 640)),
        screen: wide,
        renditions: [
          FlRendition.resolve(
              metadata: fixed,
              viewport: 'width=device-width, height=device-height')
        ]);
    await expectLater(reader.open(), throwsFormatException);
    expect(sizes, [wide]);
    await reader.close();
  });

  test('对开、方向、居中和指定页侧各按当前书脊覆盖', () {
    const metadata = {
      'rendition:orientation': 'portrait',
      'rendition:spread': 'both'
    };
    final rule = FlRendition.resolve(
        metadata: metadata,
        properties:
            'rendition:spread-landscape rendition:orientation-landscape page-spread-right');
    expect(rule.paired(wide), isTrue);
    expect(rule.paired(tall, fallback: true), isFalse);
    expect(rule.orientation, FlEpubOrientation.landscape);
    expect(rule.side, FlEpubSide.right);
    expect(
        FlRendition.resolve(properties: 'rendition:spread-portrait')
            .paired(wide),
        isTrue);
    expect(
        FlRendition.resolve(properties: 'rendition:spread-portrait')
            .paired(tall),
        isTrue);
    for (final opt in [
      'rendition:spread-none',
      'rendition:align-x-center',
      'rendition:page-spread-center'
    ]) {
      expect(
          FlRendition.resolve(metadata: metadata, properties: opt)
              .paired(wide, fallback: true),
          isFalse);
    }
    expect(
        () => FlRendition.resolve(
            properties: 'rendition:page-spread-left page-spread-right'),
        throwsFormatException);
  });

  test('关闭与加载并发时不再连接，也不提交候选页或启动队列里的下一次打开', () async {
    final entered = Completer<void>(), release = Completer<void>();
    var calls = 0;
    final reader = FlRenditionReader(
        spine: FlSpine([const FlSpineItem('a', 'EPUB/a.xhtml')]),
        source: (
          connect: (_) async => fail('关闭后不应该再连接'),
          load: (_, __) async {
            calls++;
            entered.complete();
            await release.future;
            return (html: '<p>A</p>', units: 1, entry: null);
          }
        ),
        settings: const FlSettings(),
        renditions: [
          FlRendition.resolve(metadata: fixed, viewport: 'width=200,height=300')
        ]);
    final a = expectLater(reader.open(), throwsStateError);
    await entered.future;
    final b = expectLater(reader.open(), throwsStateError);
    final close = reader.close();
    expect(reader.close(), same(close));
    release.complete();
    await Future.wait([a, b, close]);
    expect(reader.current, isNull);
    expect(calls, 1);
    expect(() => reader.open(), throwsStateError);
  });
}
