import 'dart:ui' as ui;
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:fushi_layout/flow.dart';
import 'package:fushi_layout/session.dart';
import 'package:fushi_layout/spread.dart';
import 'package:fl_view_example/page_demo.dart';
import 'reader_transport.dart';
import 'tracked_transports.dart';

void main() {
  testWidgets('窄屏换主题和显示密度保留分页位置、旧书签与连续流正文', (tester) async {
    final tracked = TrackedTransports();
    Future<FlTransport> connect() => tracked.watch(connectReader());
    final page = find.byType(FlSpreadView);
    final stream = find.byType(FlFlowView);
    FlNativePage current() => tester.widget<FlSpreadView>(page).spread.first;
    FlFlowView flow() => tester.widget<FlFlowView>(stream);
    Future<void> until(bool Function() done) async {
      final elapsed = Stopwatch()..start();
      while (!done()) {
        if (elapsed.elapsed > const Duration(seconds: 25)) {
          fail(
              '阅读器更新超时 ${tester.widgetList<Text>(find.byType(Text)).map((t) => t.data).join(" ")}');
        }
        await tester.runAsync(
            () => Future<void>.delayed(const Duration(milliseconds: 20)));
        await tester.pump(const Duration(milliseconds: 30));
      }
    }

    Future<void> background(ui.Image image, int rgba,
        {bool pageBorder = false}) async {
      final bytes = (await tester.runAsync(
          () => image.toByteData(format: ui.ImageByteFormat.rawRgba)))!;
      int matches = 0;
      for (int i = 0; i < bytes.lengthInBytes; i += 4) {
        if (bytes.getUint32(i) == rgba) matches++;
      }
      expect(matches, greaterThan(image.width * image.height ~/ 2),
          reason: '切换后的正文图片应以对应纸色为主');
      if (pageBorder) {
        // 342 × 2.75 = 940.5。底色须铺满末列，不能在白色画布上只覆盖半个像素。
        for (int y = 0; y < image.height; y++) {
          final right = ((y + 1) * image.width - 1) * 4;
          expect(bytes.getUint32(right), rgba, reason: '第 $y 行的末列没有铺满纸色');
        }
      }
    }

    Future<void> choose(String text) async {
      await tester.tap(find.byTooltip('阅读主题'));
      await tester.pumpAndSettle();
      await tester
          .tap(find.widgetWithText(CheckedPopupMenuItem<ReaderPaper>, text));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 400));
    }

    await tester.binding.setSurfaceSize(const Size(360, 740));
    addTearDown(() => tester.binding.setSurfaceSize(null));
    final ratio = ValueNotifier(2.75);
    addTearDown(ratio.dispose);
    await tester.pumpWidget(MaterialApp(
        home: ValueListenableBuilder<double>(
      valueListenable: ratio,
      builder: (context, dpr, child) => MediaQuery(
        data: MediaQuery.of(context).copyWith(devicePixelRatio: dpr),
        child: child!,
      ),
      child: PageDemo(connect: connect, initialPaired: false),
    )));
    await until(() => page.evaluate().isNotEmpty);
    expect(current().dpr, 2.75);
    await background(current().image, 0xfffdf5ff);
    final paragraph =
        current().semantics.firstWhere((item) => item.label.contains('木门后'));
    final image = find.byWidgetPredicate(
        (widget) => widget is RawImage && widget.image == current().image);
    await tester.tap(find.text('存书签'));
    await tester.pump();
    expect(find.text('已保存本次会话书签'), findsOneWidget);
    final box = tester.getRect(image);
    final point = paragraph.bounds.center;
    await tester.tapAt(box.topLeft +
        Offset(
          point.dx * box.width / current().size.width,
          point.dy * box.height / current().size.height,
        ));
    await until(() => tester.widget<FlSpreadView>(page).picks.isNotEmpty);
    expect(find.textContaining('值班员捧着'), findsOneWidget);
    expect(tester.getRect(image), box, reason: '两行选句提示不能移动正文或改变拖选坐标');
    await tester.tap(find.text('下一屏'));
    await until(() => current().index == 1);
    final anchor = current().first!.anchor.toJson();
    await tester.tap(find.text('存书签'));
    await tester.pump();
    final before = current();
    await choose('深色');
    await until(() => current() != before);
    expect(current().first!.anchor.toJson(), anchor);
    await background(current().image, 0x121212ff, pageBorder: true);
    ratio.value = 2;
    await tester.pump();
    ratio.value = 2.5;
    await tester.pump();
    await until(() => current().dpr == 2.5);
    expect(current().first!.anchor.toJson(), anchor);
    await background(current().image, 0x121212ff);
    await tester.tap(find.text('上一屏'));
    await until(() => current().index == 0);
    await tester.tap(find.text('回书签'));
    await until(() => current().index == 1);
    expect(current().first!.anchor.toJson(), anchor);
    await tester.tap(find.byTooltip('连续阅读'));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 400));
    await until(() => stream.evaluate().isNotEmpty);
    expect(flow().reader.settings.theme, 'dark');
    await background(flow().viewport.active.raster.image, 0x121212ff);
    await tester.tap(find.text('下一屏'));
    await until(() => !flow().viewport.atStart);
    final offset = flow().viewport.offset;
    await choose('纸色');
    await until(() => flow().reader.settings.theme == 'sepia');
    expect(flow().viewport.offset, closeTo(offset, 1));
    await background(flow().viewport.active.raster.image, 0xf4ecd8ff);
    await tester.tap(find.text('切到竖排'));
    await until(() => flow().reader.vertical);
    expect(flow().reader.settings.theme, 'sepia');
    await background(flow().viewport.active.raster.image, 0xf4ecd8ff);
    await tester.pumpWidget(const SizedBox());
    await until(() => tracked.done);
    tracked.verify();
  });

  testWidgets('原生对开缩放后点击、跨缝拖选、翻页和跨方向书签', (tester) async {
    await tester.binding.setSurfaceSize(const Size(940, 710));
    addTearDown(() => tester.binding.setSurfaceSize(null));
    final processes = TrackedTransports();
    Future<FlTransport> connect() => processes.watch(connectReader());
    await tester.pumpWidget(MaterialApp(home: PageDemo(connect: connect)));
    final view = find.byType(FlSpreadView);
    FlSpreadView current() => tester.widget<FlSpreadView>(view);
    FlSpread spread() => current().spread;
    Future<void> until(bool Function() done) async {
      final t = Stopwatch()..start();
      while (!done()) {
        if (t.elapsed > const Duration(seconds: 15))
          fail(
              '等待分页超时 ${tester.widgetList<Text>(find.byType(Text)).map((t) => t.data).join(" ")}');
        await tester.runAsync(
            () => Future<void>.delayed(const Duration(milliseconds: 20)));
        await tester.pump(const Duration(milliseconds: 20));
      }
    }

    Offset point(FlNativePage p, FlPagePoint q) {
      final image =
          find.byWidgetPredicate((w) => w is RawImage && w.image == p.image);
      final box = tester.getRect(image);
      return box.topLeft +
          Offset(q.rect.center.dx * box.width / p.size.width,
              q.rect.center.dy * box.height / p.size.height);
    }

    Future<void> turn(String label) async {
      final previous = spread();
      await tester.tap(find.text(label));
      await until(() => view.evaluate().isNotEmpty && spread() != previous);
    }

    await until(() => view.evaluate().isNotEmpty);
    expect(spread().first.index, 0);
    expect(spread().second!.index, 1);
    final first = spread().first, second = spread().second!;
    final a = point(first, first.last!), b = point(second, second.first!);
    expect(b.dx, greaterThan(a.dx));
    await tester.tapAt(b);
    await until(() => current().picks.isNotEmpty);
    final firstHit = current().picks.first;
    expect(firstHit.anchor?.unit, second.first!.anchor.unit,
        reason:
            '页 ${firstHit.origin} 命中 ${firstHit.path} ${firstHit.position} 预期 ${second.first}');
    await tester.tap(find.text('存书签'));
    await tester.pump();
    final drag = await tester.startGesture(b);
    await tester.pump(const Duration(milliseconds: 650));
    await drag.moveTo(a);
    await tester.pump();
    await drag.up();
    await until(() =>
        current().picks.length == 2 &&
        current().picks.first.selection!.backward);
    for (final pick in current().picks) {
      expect(pick.selection!.rects, isNotEmpty);
      expect(pick.selection!.text, current().picks.first.selection!.text);
    }
    await tester.drag(view, const Offset(-220, 0));
    await until(() => spread().first.index == 2);
    expect(current().picks, isEmpty);
    await turn('单页');
    expect(spread().paired, false);
    expect(spread().first.index, 2);
    await turn('回书签');
    expect(spread().first.index, 1);
    await turn('对开');
    await turn('切到竖排');
    expect(spread().reverse, true);
    expect(spread().right!.index, 0);
    expect(spread().left!.index, 1);
    final right = spread().right!, left = spread().left!;
    final rightStart = point(right, right.first!),
        leftStart = point(left, left.first!);
    expect(rightStart.dx, greaterThan(leftStart.dx));
    await tester.tapAt(leftStart);
    await until(() => current().picks.isNotEmpty);
    expect(current().picks.first.anchor!.unit, left.first!.anchor.unit);
    await tester.drag(view, const Offset(220, 0));
    await until(() => spread().first.index == 2);
    await turn('上一屏');
    expect(spread().first.index, 0);
    await tester.tapAt(point(spread().first, spread().first.first!));
    await until(() => find.text('旧线笔记').evaluate().isNotEmpty);
    await turn('返回原文');
    expect(find.text('河岸小站'), findsOneWidget);
    final link = tester.semantics
        .simulatedAccessibilityTraversal()
        .singleWhere((n) => n.label == '河岸小站' && n.flagsCollection.isLink);
    expect(link.getSemanticsData().hasAction(ui.SemanticsAction.tap), true);
    link.owner!.performAction(link.id, ui.SemanticsAction.tap);
    await until(() => find.text('旧线笔记').evaluate().isNotEmpty);
    await turn('返回原文');
    final firstChapter = spread().first.first!.anchor.chapter;
    final count = spread().first.pages;
    for (int i = 2; i < count; i += 2) {
      await turn('下一屏');
    }
    final tail = spread().first.index;
    await tester.drag(view, const Offset(220, 0));
    await until(() => find.text('沿河的钟声').evaluate().isNotEmpty);
    expect(spread().first.index, 0);
    await turn('上一屏');
    expect(spread().first.index, tail);
    expect(spread().first.first!.anchor.chapter, firstChapter);
    await turn('下一屏');
    expect(find.text('沿河的钟声'), findsOneWidget);
    await turn('回书签');
    expect(spread().first.first!.anchor.chapter, firstChapter);
    expect(spread().first.index, 0);
    await tester.pumpWidget(const SizedBox());
    await until(() => processes.done);
    processes.verify();
  });
  testWidgets('奇数末页保留空白侧，空白和中缝不会命中文字', (tester) async {
    final transport = (await tester.runAsync(connectReader))!;
    final session = FlSession(transport);
    addTearDown(session.close);
    final raster = (await tester.runAsync(() => session.loadChapter(
        '<!doctype html><link rel="stylesheet" href="fonts.css"><style>body{margin:0;font-family:var(--fl-font-han-simplified)}p{margin:0}p+p{break-before:page}</style><body><p>山</p><p>海</p><p>天</p>',
        const FlSettings(size: Size(200, 250)),
        chapter: 'three',
        units: 3)))!;
    raster.image.dispose();
    for (final rtl in [false, true]) {
      final last = (await tester.runAsync(() => FlSpread.open(
          session, raster.version, 2,
          paired: true, reverse: rtl)))!;
      expect(last.first.pages, 3);
      expect(last.previous, 0);
      expect(last.next, isNull);
      expect(last.second, isNull);
      final taps = <FlPageLocation>[];
      await tester.pumpWidget(MaterialApp(
          home: Center(
              child: SizedBox(
                  width: 416,
                  height: 250,
                  child: FlSpreadView(
                      spread: last, onPick: (p, _) => taps.add(p))))));
      final middle = tester.getCenter(find.byType(FlSpreadView));
      await tester.tapAt(middle);
      await tester.tapAt(middle + Offset(rtl ? -108 : 108, 0));
      expect(taps, isEmpty);
      await tester.tapAt(middle + Offset(rtl ? 108 : -108, 0));
      expect(taps.single.page, 2);
      expect(taps.single.point, const Offset(100, 125));
      await tester.pumpWidget(const SizedBox());
      last.dispose();
    }
  });
}
