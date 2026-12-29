// 用 Fushi 工作区的实际 Flutter 包、数据库与阅读器逻辑，连接本仓库编译出的宿主进程。
// 只用自建临时库和 smoke.py 的第二本原创书，不接收用户数据库路径。
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:flutter_test/flutter_test.dart';
import 'package:fushi/src/reader/reader_bookmark_logic.dart';
import 'package:fushi/src/reader/reader_exit_flush.dart';
import 'package:fushi/src/pages/implementations/reader_fushi_page.dart'
    show readerPositionSaveArgs;
import 'package:fushi_audio/fushi_audio.dart';
import 'package:fushi_core/fushi_core.dart';
import 'package:sqlite3/sqlite3.dart' as sqlite;

import 'native_bookmark_replay.dart';

Map<String, dynamic> readMap(String path) =>
    jsonDecode(File(path).readAsStringSync()) as Map<String, dynamic>;

Future<void> seed(String path, int section) async {
  final fresh = FushiDatabase.atFile(path, isMainProcess: false);
  try {
    await fresh.getAllTags();
  } finally {
    await fresh.close();
  }
  // 与 Fushi migration_v127_bookmark_char_offset_test 的旧表构造方法一致。
  final raw = sqlite.sqlite3.open(path);
  try {
    raw.execute('ALTER TABLE bookmarks DROP COLUMN char_offset');
    raw.execute('ALTER TABLE bookmarks DROP COLUMN chapter_key');
    raw.execute(
      "INSERT INTO bookmarks (book_uid,section_index,norm_char_offset,label,created_at) VALUES ('b02',?,5000,'legacy',1000)",
      [section],
    );
    raw.execute('PRAGMA user_version = 126');
  } finally {
    raw.dispose();
  }
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  test('迁移旧书签，实际滚动后经退出探针落库，跨会话核对精确位置', () async {
    final root = Platform.environment['FL_READER_ROOT']!;
    final out = Platform.environment['FL_READER_CASES']!;
    final result = Platform.environment['FL_READER_RESULT']!;
    final manifest = readMap('$out/manifest.json');
    final batch = manifest['run'] as String;
    final String? comparisonId = manifest['comparison']?['id'] as String?;
    expect(batch, matches(RegExp(r'^run-[a-zA-Z0-9]{6}$')));
    final dir = '$out/$batch';
    final book = (manifest['books'] as List).singleWhere(
      (b) => b['id'] == 'b02',
    );
    final temp = Directory.systemTemp.createTempSync('fl-reader-');
    addTearDown(() => temp.deleteSync(recursive: true));
    final fonts = <String, Uint8List>{};
    for (final f in readMap('$root/conformance/fonts/fonts.json')['files']) {
      final name = f['file'] as String;
      expect(name, matches(RegExp(r'^[a-zA-Z0-9_.-]+$')));
      fonts['__fl_fonts/$name'] = await File(
        '$root/conformance/fonts/files/$name',
      ).readAsBytes();
    }
    final library = Platform.environment['FL_DART_LIBRARY'];
    final native = library != null && library.isNotEmpty;
    final records = <Map<String, dynamic>>[];
    for (final section in [0, 1]) {
      final chapter = book['chapters'][section];
      expect(chapter['index'], section);
      final total = chapter['study']['total'] as int;
      final key = '$batch/b02/$section';
      for (final (origin, target, sample) in [
        ('phone-horizontal', 'desktop-vertical', 7),
        ('phone-vertical', 'desktop-horizontal', 7),
        ('desktop-horizontal', 'phone-vertical', 4),
        ('desktop-vertical', 'phone-horizontal', 5),
      ]) {
        final path = '${temp.path}/$section-$origin.db';
        await seed(path, section);
        late BookmarkPoint saved;
        late int norm;
        for (final profile in [origin, target]) {
          final first = profile == origin;
          final config = (manifest['profiles'] as List).singleWhere(
            (p) => p['id'] == profile,
          );
          final caseId = 'b02/ch000$section/$profile';
          final map = readMap('$dir/cases/$caseId/anchor-map.json');
          expect(map['caseId'], caseId);
          expect(map['pass'], true);
          expect(map['comparisonId'], comparisonId);
          for (final stage in ['render', 'baseline']) {
            final savedStage = readMap('$dir/cases/$caseId/$stage.json');
            expect(map['version'], savedStage['version']);
            if (stage == 'baseline') {
              expect(savedStage['comparison']?['id'], comparisonId);
            }
          }
          final entry =
              'EPUB/${section == 0 ? "one" : "two"}.fl-$section-$profile.html';
          final html = await File('$dir/books/b02/$entry').readAsString();
          final db = FushiDatabase.atFile(path, isMainProcess: false);
          try {
            final store = ReaderProgressStore(db);
            final opened = await store.findByBookUid('b02');
            final bookmarks = BookmarkRepository(db);
            final rows = await bookmarks.getBookmarks('b02');
            expect(rows, hasLength(first ? 1 : 2));
            expect(rows.last.charOffset, -1);
            expect(rows.last.normCharOffset, 5000);
            final jump = readerBookmarkJumpFor(rows.first);
            expect(jump.section, section);
            if (first) {
              expect(opened, isNull);
              expect(jump.progress, 0.5);
              expect(jump.charOffset, -1);
            } else {
              expect(opened!.bookUid, 'b02');
              expect(opened.sectionIndex, section);
              expect(opened.normCharOffset, norm);
              expect(opened.charOffset, saved.unit);
              expect(jump.charOffset, opened.charOffset);
              final range = (
                section: section,
                charStart: jump.charOffset,
                charEnd: jump.charOffset + 1,
                chapterCharCount: total,
              );
              expect(readerBookmarkOnPage([rows.last], range), isNull);
              expect(readerBookmarkOnPage(rows, range), same(rows.first));
            }
            final session = await BookmarkSession.open(
              root: root,
              library: library,
              fonts: fonts,
              html: html,
              entry: entry,
              chapter: key,
              units: total,
              size: ui.Size(
                (config['width'] as num).toDouble(),
                (config['height'] as num).toDouble(),
              ),
              dpr: (config['dpr'] as num).toDouble(),
              mode: chapter['served'][profile]['writingMode'] as String,
            );
            try {
              if (!first) {
                final exact = opened!.charOffset!;
                final point = await session.restore(
                  exact,
                  opened.normCharOffset,
                );
                expect(point.anchor, saved.anchor);
                expect(
                  (point.path, point.nodeIndex, point.offset),
                  (saved.path, saved.nodeIndex, saved.offset),
                );
                await session.checkHit(point.rect.center, saved);
                await session.checkPage(exact, opened.normCharOffset, saved);
                records.add({
                  'caseId': caseId,
                  'version': map['version'],
                  'unit': exact,
                  'path': point.path,
                  'node': point.nodeIndex,
                  'offset': point.offset,
                  'native': native,
                });
                continue;
              }
              final next = await session.restore(
                jump.charOffset,
                (jump.progress * 10000).round(),
              );
              final ref = (map['bookmarks'] as List).singleWhere(
                (m) => m['norm'] == 5000,
              );
              expect(next.unit, ref['unit']);
              // 只从参考端取滚动坐标。退出读数和精确位置必须由宿主自己给出。
              final frame = map['windows'][sample];
              await session.move(
                ui.Offset(
                  (frame['x'] as num).toDouble(),
                  (frame['y'] as num).toDouble(),
                ),
              );
              final progress = store.openSession(
                'b02',
                opened: opened,
                anchorOf: (p) => p.charOffset == null
                    ? ReaderCharAnchor.unmeasured
                    : ReaderCharAnchor.exact(p.charOffset!),
              );
              try {
                late BookmarkWindow window;
                final live = await flushWithBoundedProbe(
                  probe: () async {
                    window = await session.readingWindow();
                    saved = window.point;
                  },
                  probeBudget: kReaderExitProbeBudget,
                  onProbeFailure: (e, s) => fail('退出探针失败 $e'),
                  persist: () async {
                    final args = readerPositionSaveArgs(
                      progress: window.progress,
                      charOffset: saved.unit,
                    );
                    norm = args.normCharOffset;
                    final outcome = await progress.commit(
                      sectionIndex: section,
                      normCharOffset: norm,
                      charAnchor: ReaderCharAnchor.exact(args.charOffset!),
                    );
                    expect(outcome.inPlace, true);
                  },
                );
                expect(live, true);
                expect(
                  [window.read, saved.unit, window.end],
                  [frame['read'], frame['start'], frame['end']],
                );
                expect(norm, ((frame['read'] as int) / total * 10000).round());
                if (origin.startsWith('desktop')) {
                  expect(window.read, isNot(saved.unit));
                  expect(window.atEnd, origin == 'desktop-horizontal');
                }
                expect(saved.unit, greaterThan(next.unit));
                // 被首边裁掉的字形仍可能是精确锚。只点击用户还能看见的部分。
                final visible = saved.rect.intersect(
                  ui.Offset.zero & session.size,
                );
                expect(visible.isEmpty, isFalse);
                await session.checkHit(visible.center, saved);
                await bookmarks.addBookmark(
                  'b02',
                  Bookmark(
                    sectionIndex: section,
                    normCharOffset: norm,
                    label: 'exact',
                    createdAt: DateTime.fromMillisecondsSinceEpoch(2000),
                    charOffset: saved.unit,
                  ),
                );
              } finally {
                await progress.close();
              }
            } finally {
              await session.close();
            }
          } finally {
            await db.close();
          }
        }
      }
    }
    expect(records, hasLength(8));
    await File(result).writeAsString(
      jsonEncode({
        'run': batch,
        'comparisonId': comparisonId,
        'records': records,
      }),
    );
  }, timeout: const Timeout(Duration(minutes: 4)));
}
