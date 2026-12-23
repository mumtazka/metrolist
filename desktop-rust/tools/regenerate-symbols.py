#!/usr/bin/env python3
"""Render Metrolist's Material Symbols from its shared Kotlin source.
Usage: python tools/regenerate-symbols.py /path/to/upstream/shared/src/commonMain/kotlin/com/metrolist/shared/ui/icons
Requires librsvg (rsvg-convert) and Pillow.
"""
import base64, io, json, pathlib, re, subprocess, sys, zlib
from PIL import Image
root = pathlib.Path(__file__).resolve().parents[1] / 'src/material'
source = pathlib.Path(sys.argv[1])
symbols = {}
for f in source.glob('MetrolistIcons*.kt'):
    symbols.update(re.findall(r'name\s*=\s*"([^"]+)",\s*pathData\s*=\s*"([^"]+)"', f.read_text()))
old = json.loads((root/'svg-paths.json').read_text())
preferred = {
    'HomeOutlined':'Outlined.Home','LibraryMusicOutlined':'Outlined.LibraryMusic',
    'History':'Filled.MusicHistory','HistoryOutlined':'Outlined.MusicHistory',
    'Statistics':'Filled.SsidChart','StatisticsOutlined':'Outlined.SsidChart',
    'Together':'Filled.Groups','TogetherOutlined':'Outlined.Group',
    'AccountCircle':'Outlined.AccountCircle','Refresh':'Filled.Refresh','SettingsOutlined':'Outlined.Settings',
    'Lyrics':'Outlined.Lyrics','MoreVert':'Filled.MoreVert','Share':'Filled.Share',
    'Edit':'Outlined.Edit','Delete':'Outlined.Delete','ArrowLeft':'AutoMirrored.Filled.KeyboardArrowLeft',
    'ArrowRight':'AutoMirrored.Filled.KeyboardArrowRight','GridView':'Outlined.GridView',
    'List':'AutoMirrored.Filled.List','Fullscreen':'Outlined.Fullscreen',
    'Favorite':'Rounded.Favorite','FavoriteBorder':'Rounded.FavoriteBorder',
    'PlayArrow':'Rounded.PlayArrow','Pause':'Rounded.Pause','SkipNext':'Rounded.SkipNext',
    'SkipPrevious':'Rounded.SkipPrevious','Shuffle':'Rounded.Shuffle','Repeat':'Rounded.Repeat',
    'RepeatOne':'Rounded.RepeatOne','QueueMusic':'AutoMirrored.Rounded.QueueMusic',
}
data = {}
for name in set(old)|set(preferred):
    symbol = preferred.get(name) or next((key for key in [f'Filled.{name}', f'Outlined.{name}', f'AutoMirrored.Filled.{name}', f'Rounded.{name}'] if key in symbols), None)
    if symbol in symbols:
        data[name] = dict(source=symbol, d=symbols[symbol], viewBox='0 -960 960 960')
    else:
        data[name] = dict(source=old[name]['class'],d=old[name]['d'],viewBox='0 0 24 24')
names=sorted(data)
cols=8; tile=48; rows=(len(names)+cols-1)//cols
atlas=Image.new('L',(cols*tile,rows*tile))
for i,name in enumerate(names):
    item=data[name]
    svg=f'<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48" viewBox="{item["viewBox"]}"><path fill="white" d="{item["d"]}"/></svg>'
    png=subprocess.check_output(['rsvg-convert','-w','48','-h','48'],input=svg.encode())
    alpha=Image.open(io.BytesIO(png)).convert('RGBA').getchannel('A')
    assert alpha.getextrema()[1]>200 and alpha.getextrema()[0]==0,name
    atlas.paste(alpha,((i%cols)*tile,(i//cols)*tile))
(root/'upstream-symbols.json').write_text(json.dumps(data,indent=2,sort_keys=True)+'\n')
(root/'alpha.base64').write_text(base64.b64encode(zlib.compress(atlas.tobytes(),9)).decode()+'\n')
p=root/'mod.rs'
s=p.read_text()
s=re.sub(r'const ROWS: usize = \d+;',f'const ROWS: usize = {rows};',s)
s=re.sub(r'const GLYPHS: &\[&str\] = &\[.*?\];','const GLYPHS: &[&str] = &[\n'+''.join(f'    "{name}",\n' for name in names)+'];',s,flags=re.S)
s=s.replace('compose-material-icons-1.7.3','metrolist-upstream-symbols-8cc5002').replace('Compose Material Rounded','Metrolist Material Symbols')
p.write_text(s)
print(f'{len(names)} glyphs, {sum(1 for item in data.values() if item["viewBox"].startswith("0 -"))} exact official Kotlin symbols')
