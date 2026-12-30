// 应用包与工作树分别解释自己的绘制协议。共享测试只比较宿主已解析的学习位置，
// 不在传输层改写、过滤或重放命令，也不把一侧解析好的帧交给另一侧。
import 'dart:io';
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:flutter_test/flutter_test.dart';
import 'package:fushi_layout/fushi_layout.dart' as app;
import 'package:fushi_layout/preview_transport.dart' as app;
import 'package:fushi_layout/reader.dart' as app;
import 'package:fushi_layout/session.dart' as app;

import '../../../../bindings/flutter/lib/fushi_layout.dart' as binding;
import '../../../../bindings/flutter/lib/native_transport.dart' as binding;
import '../../../../bindings/flutter/lib/reader.dart' as binding;
import '../../../../bindings/flutter/lib/session.dart' as binding;

typedef BookmarkPoint = ({
  Map<String, dynamic> anchor,
  int unit,
  String path,
  int nodeIndex,
  int offset,
  ui.Rect rect,
});
typedef BookmarkWindow = ({
  BookmarkPoint point,
  int read,
  int end,
  bool atEnd,
  double progress,
});

/// 先让各自的绑定完整解析帧、命中和高亮命令，再比较共同的定位字段。应用包与工作树同名的类是不同类型。
BookmarkPoint _point(Object p) {
  final (anchor, path, index, offset, rect) = switch (p) {
    app.FlChapterPoint() => (
      p.anchor.toJson(),
      p.path,
      p.nodeIndex,
      p.offset,
      p.rect,
    ),
    binding.FlChapterPoint() => (
      p.anchor.toJson(),
      p.path,
      p.nodeIndex,
      p.offset,
      p.rect,
    ),
    _ => throw StateError('缺少可核对的阅读位置'),
  };
  return (
    anchor: anchor,
    unit: anchor['unit'] as int,
    path: path,
    nodeIndex: index,
    offset: offset,
    rect: rect,
  );
}

final class BookmarkSession {
  BookmarkSession._(
    this._app,
    this._native,
    this.html,
    this.entry,
    this.chapter,
    this.units,
    this.size,
    this.dpr,
    this.mode,
  );

  final app.FlSession? _app;
  final binding.FlSession? _native;
  final String html, entry, chapter, mode;
  final int units;
  final ui.Size size;
  final double dpr;
  app.FlRaster? _appFrame;
  binding.FlRaster? _nativeFrame;

  static Future<BookmarkSession> open({
    required String root,
    required String? library,
    required Map<String, Uint8List> fonts,
    required String html,
    required String entry,
    required String chapter,
    required int units,
    required ui.Size size,
    required double dpr,
    required String mode,
  }) async {
    app.FlSession? preview;
    binding.FlSession? native;
    if (library == null || library.isEmpty) {
      preview = app.FlSession(
        await app.PreviewTransport.start(
          executable:
              '$root/target/release/examples/fl_view_host${Platform.isWindows ? ".exe" : ""}',
          read: (kind, key, limit) async {
            final bytes = fonts[key];
            return kind == 'font' && bytes != null && bytes.length <= limit
                ? bytes
                : null;
          },
        ),
      );
    } else {
      final transport = await binding.FlNativeTransport.start(
        libraryPath: library,
        assets: fonts.entries.map(
          (f) =>
              binding.FlNativeAsset(binding.FlAssetKind.font, f.key, f.value),
        ),
      );
      native = binding.FlSession(transport);
    }
    return BookmarkSession._(
      preview,
      native,
      html,
      entry,
      chapter,
      units,
      size,
      dpr,
      mode,
    );
  }

  // 同一实例一次只保留一张连续阅读帧。切换到新帧时释放旧图，即使后续断言失败也可完整清理。
  Future<void> _load({required bool paged}) async {
    final preview = _app;
    if (preview != null) {
      final next = await preview.loadChapter(
        paged ? app.fushiNativePageDocument(html) : html,
        app.FlSettings(size: size, dpr: dpr, mode: mode),
        chapter: chapter,
        entry: entry,
        units: units,
      );
      _appFrame?.image.dispose();
      _appFrame = next;
    } else {
      final next = await _native!.loadChapter(
        paged ? binding.fushiNativePageDocument(html) : html,
        binding.FlSettings(size: size, dpr: dpr, mode: mode),
        chapter: chapter,
        entry: entry,
        units: units,
      );
      _nativeFrame?.image.dispose();
      _nativeFrame = next;
    }
  }

  Future<BookmarkPoint> restore(int offset, int norm) async {
    await _load(paged: false);
    final preview = _app;
    if (preview != null) {
      final next = await preview.restoreBookmark(
        _appFrame!,
        chapter: chapter,
        charOffset: offset,
        normCharOffset: norm,
      );
      _appFrame!.image.dispose();
      _appFrame = next.page;
      expect(
        next.landing,
        offset < 0
            ? app.FlBookmarkLanding.approximate
            : app.FlBookmarkLanding.exact,
      );
      return _point(next.point!);
    }
    final next = await _native!.restoreBookmark(
      _nativeFrame!,
      chapter: chapter,
      charOffset: offset,
      normCharOffset: norm,
    );
    _nativeFrame!.image.dispose();
    _nativeFrame = next.page;
    expect(
      next.landing,
      offset < 0
          ? binding.FlBookmarkLanding.approximate
          : binding.FlBookmarkLanding.exact,
    );
    return _point(next.point!);
  }

  Future<void> move(ui.Offset target) async {
    final preview = _app;
    if (preview != null) {
      final old = _appFrame!;
      final moved = await preview.scrollTo(old.version, target);
      old.image.dispose();
      _appFrame = moved;
      expect(moved.offset, isNot(old.offset));
    } else {
      final old = _nativeFrame!;
      final moved = await _native!.scrollTo(old.version, target);
      old.image.dispose();
      _nativeFrame = moved;
      expect(moved.offset, isNot(old.offset));
    }
  }

  Future<BookmarkWindow> readingWindow() async {
    final preview = _app;
    if (preview != null) {
      final w = await preview.readingWindow(_appFrame!);
      return (
        point: _point(w.point!),
        read: w.read,
        end: w.end,
        atEnd: w.atEnd,
        progress: w.progress!,
      );
    }
    final w = await _native!.readingWindow(_nativeFrame!);
    return (
      point: _point(w.point!),
      read: w.read,
      end: w.end,
      atEnd: w.atEnd,
      progress: w.progress!,
    );
  }

  Future<void> checkHit(ui.Offset xy, BookmarkPoint expected) async {
    final preview = _app;
    final anchor = preview != null
        ? (await preview.hit(_appFrame!.version, xy)).anchor?.toJson()
        : (await _native!.hit(_nativeFrame!.version, xy)).anchor?.toJson();
    expect(anchor, expected.anchor);
  }

  // 用同一条已落库的书签独立选页，不传旧页号。
  Future<void> checkPage(int offset, int norm, BookmarkPoint expected) async {
    await _load(paged: true);
    final preview = _app;
    void check(Map<String, dynamic> anchor, String path, int node, int start) {
      expect(anchor, expected.anchor);
      expect(
        (path, node, start),
        (expected.path, expected.nodeIndex, expected.offset),
      );
    }

    if (preview != null) {
      final page = await preview.pageForBookmark(
        _appFrame!.version,
        chapter: chapter,
        charOffset: offset,
        normCharOffset: norm,
      );
      try {
        expect(page.landing, app.FlBookmarkLanding.exact);
        expect(page.unplaced, 0);
        expect(page.ordered, true);
        final pos = page.selected!;
        check(pos.anchor.toJson(), pos.path, pos.nodeIndex, pos.offset);
      } finally {
        page.image.dispose();
      }
    } else {
      final page = await _native!.pageForBookmark(
        _nativeFrame!.version,
        chapter: chapter,
        charOffset: offset,
        normCharOffset: norm,
      );
      try {
        expect(page.landing, binding.FlBookmarkLanding.exact);
        expect(page.unplaced, 0);
        expect(page.ordered, true);
        final pos = page.selected!;
        check(pos.anchor.toJson(), pos.path, pos.nodeIndex, pos.offset);
      } finally {
        page.image.dispose();
      }
    }
  }

  Future<void> close() async {
    _appFrame?.image.dispose();
    _nativeFrame?.image.dispose();
    await (_app?.close() ?? _native!.close());
  }
}
