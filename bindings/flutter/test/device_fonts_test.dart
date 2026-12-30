import 'dart:io';
import 'dart:typed_data';
import 'package:flutter_test/flutter_test.dart';
import 'package:fushi_layout/device_fonts.dart';

void main() {
  test('同一字体的预组合与分解写法都参与语种回退，不改文件路径', () {
    final file = File('/Fonts/ヒラキ\u3099ノ角コ\u3099シック W3.ttc');
    final jp = FlDeviceFont(file);
    final latin = FlDeviceFont(File('/Fonts/Arial.ttf'));
    final chain = FlDeviceFont.fallback([latin, jp], japaneseFirst: true);
    expect(chain, [jp, latin]);
    expect(chain.first.file.path, file.path);
    expect(jp.label, 'ヒラギノ角ゴシック W3.ttc  #0');
    expect(
        FlDeviceFont.searchKey('CafÉ'), FlDeviceFont.searchKey('CAFE\u0301'));
    expect(FlDeviceFont.searchKey('Ａ'), isNot(FlDeviceFont.searchKey('A')));
    expect(FlDeviceFont.searchKey('Г'), isNot(FlDeviceFont.searchKey('Ґ')));
  });

  test('排序采用与检索相同的规范形式，打开时保留原始名称', () async {
    final dir = await Directory.systemTemp.createTemp('font-order-');
    addTearDown(() => dir.delete(recursive: true));
    final header = ByteData(12)..setUint32(0, 0x00010000);
    for (final name in ['e\u0301.ttf', 'f.ttf']) {
      await File('${dir.path}/$name').writeAsBytes(header.buffer.asUint8List());
    }
    final catalog = await FlDeviceFont.enumerate(roots: [dir]);
    expect(catalog.map((f) => f.label), ['f.ttf  #0', 'é.ttf  #0']);
    expect(await catalog.last.load(12), header.buffer.asUint8List());
  });

  test('枚举排除无效文件、重复目录和过大索引，按字面选择', () async {
    final dir = await Directory.systemTemp.createTemp('font-enumeration-');
    addTearDown(() => dir.delete(recursive: true));
    File file(String name) => File('${dir.path}/$name');
    final header = ByteData(12)
      ..setUint32(0, 0x74746366)
      ..setUint32(8, 3);
    await file('NotoSansCJK-Regular.ttc')
        .writeAsBytes(header.buffer.asUint8List());
    await file('Bad.ttf').writeAsBytes([1]);
    await file('not-a-font.txt').writeAsBytes(header.buffer.asUint8List());
    header.setUint32(8, 0xffffffff);
    await file('bad.otc').writeAsBytes(header.buffer.asUint8List());
    header.setUint32(0, 0x10000);
    await file('Arial.ttf').writeAsBytes(header.buffer.asUint8List());
    final all = await FlDeviceFont.enumerate(
        roots: [dir, dir, Directory('${dir.path}/absent')]);
    expect(all.map((f) => f.index), [0, 0, 1, 2]);
    expect(FlDeviceFont.fallback(all).first.index, 2);
    expect(FlDeviceFont.fallback(all, japaneseFirst: true).first.index, 0);
    final chain = FlDeviceFont.fallback(all, selected: all[2]);
    expect(chain.map((f) => f.name), ['NotoSansCJK-Regular.ttc', 'Arial.ttf']);
    expect(chain.first.index, 1);
    expect((await chain.first.load(12)).length, 12);
    await expectLater(chain.first.load(11), throwsFormatException);
    await expectLater(FlDeviceFont(chain.first.file, index: 3).load(12),
        throwsFormatException);
    await expectLater(FlDeviceFont(chain.first.file, index: -1).load(12),
        throwsArgumentError);
    await expectLater(FlDeviceFont.enumerate(roots: [Directory('relative')]),
        throwsArgumentError);
  });

  test('回退链在总字节预算内选择字面，超出时继续检查较小的同语种候选', () async {
    final dir = await Directory.systemTemp.createTemp('font-budget-');
    addTearDown(() => dir.delete(recursive: true));
    // 只写文件头并延长文件，不读取或复制整份大字体。
    Future<void> create(String name, int size) async {
      final file = await File('${dir.path}/$name').open(mode: FileMode.write);
      try {
        final header = ByteData(12)
          ..setUint32(0, 0x74746366)
          ..setUint32(8, 2);
        await file.writeFrom(header.buffer.asUint8List());
        await file.truncate(size);
      } finally {
        await file.close();
      }
    }

    await create('choice.ttc', FlDeviceFont.maxBytes);
    await create('msyh.ttc', FlDeviceFont.maxBytes - 24);
    await create('meiryo.ttc', 25);
    await create('YuGothM.ttc', 12);
    await create('Arial.ttf', 12);
    await create('seguisym.ttf', 12);
    final catalog = await FlDeviceFont.enumerate(roots: [dir]);
    final choice = catalog
        .singleWhere((font) => font.name == 'choice.ttc' && font.index == 1);
    final chain = FlDeviceFont.fallback(catalog, selected: choice);
    expect(chain.first, same(choice));
    expect(chain.map((f) => f.name),
        ['choice.ttc', 'msyh.ttc', 'YuGothM.ttc', 'Arial.ttf']);
    expect(chain.fold<int>(0, (n, f) => n + f.file.lengthSync()),
        FlDeviceFont.maxTotal);
    // 目录只是选择依据。文件变化时仍须核对本轮实际剩余容量。
    await create('Arial.ttf', 13);
    await expectLater(chain.last.load(12), throwsFormatException);
  });

  test('多语种回退链分离拉丁与阿拉伯语并覆盖韩语、天城文、符号与表情', () async {
    final dir = await Directory.systemTemp.createTemp('font-multilingual-');
    addTearDown(() => dir.delete(recursive: true));
    final sfntHeader = ByteData(12)..setUint32(0, 0x00010000);
    final bytes = sfntHeader.buffer.asUint8List();
    for (final name in [
      'msyh.ttc',
      'Meiryo.ttc',
      'malgun.ttf',
      'Arial.ttf',
      'NotoNaskhArabic-Regular.ttf',
      'Nirmala.ttf',
      'LeelawUI.ttf',
      'seguisym.ttf',
      'seguiemj.ttf',
    ]) {
      final header = name.endsWith('.ttc')
          ? (ByteData(12)
                ..setUint32(0, 0x74746366)
                ..setUint32(8, 1))
              .buffer
              .asUint8List()
          : bytes;
      await File('${dir.path}/$name').writeAsBytes(header);
    }
    final all = await FlDeviceFont.enumerate(roots: [dir]);
    final chain = FlDeviceFont.fallback(all);
    final names = chain.map((f) => f.name.toLowerCase()).toList();
    expect(names, contains('msyh.ttc'));
    expect(names, contains('meiryo.ttc'));
    expect(names, contains('malgun.ttf'));
    expect(names, contains('arial.ttf'));
    expect(names, contains('notonaskharabic-regular.ttf'));
    expect(names, contains('nirmala.ttf'));
    expect(names, contains('leelawui.ttf'));
    expect(names, contains('seguisym.ttf'));
    expect(names, contains('seguiemj.ttf'));
    expect(chain.length, lessThanOrEqualTo(FlDeviceFont.maxCount));
  });
}
