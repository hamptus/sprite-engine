-- Generates the committed .aseprite compatibility fixtures.
--
-- Regenerate (from the repo root) with:
--   aseprite -b --script-param out=crates/sprite-core/tests/fixtures/aseprite --script crates/sprite-core/tests/fixtures/gen/make_fixtures.lua
--
-- The --script-param must come before --script, or the script runs without it.
--
-- Aseprite is only a local test reference. These files are generated once and committed so the
-- Rust tests can read them without Aseprite installed.

local out = app.params["out"]
if out == nil or out == "" then
  error("missing --script-param out=<dir>")
end

local pc = app.pixelColor

local function save(sprite, name)
  sprite:saveAs(app.fs.joinPath(out, name .. ".aseprite"))
  sprite:close()
end

-- Fills the cel image of `layer` at `frame` using fn(x, y) -> pixel value.
local function paint(sprite, layer, frame, fn, mode)
  local img = Image(sprite.width, sprite.height, mode or sprite.colorMode)
  for y = 0, sprite.height - 1 do
    for x = 0, sprite.width - 1 do
      local v = fn(x, y)
      if v ~= nil then img:drawPixel(x, y, v) end
    end
  end
  return sprite:newCel(layer, frame, img, Point(0, 0))
end

local function gradient(x, y)
  return pc.rgba(x * 16 + 8, y * 16 + 8, 255 - x * 24, 255)
end

local function overlay_pattern(x, y)
  if (x + y) % 5 == 0 then return nil end
  return pc.rgba(255 - y * 20, 60 + x * 20, (x * y * 7) % 256, 64 + ((x + y) * 12) % 192)
end

-- One fixture per blend mode.
local blend_modes = {
  { "normal", BlendMode.NORMAL },
  { "multiply", BlendMode.MULTIPLY },
  { "screen", BlendMode.SCREEN },
  { "overlay", BlendMode.OVERLAY },
  { "darken", BlendMode.DARKEN },
  { "lighten", BlendMode.LIGHTEN },
  { "color_dodge", BlendMode.COLOR_DODGE },
  { "color_burn", BlendMode.COLOR_BURN },
  { "hard_light", BlendMode.HARD_LIGHT },
  { "soft_light", BlendMode.SOFT_LIGHT },
  { "difference", BlendMode.DIFFERENCE },
  { "exclusion", BlendMode.EXCLUSION },
  { "hue", BlendMode.HUE },
  { "saturation", BlendMode.SATURATION },
  { "color", BlendMode.COLOR },
  { "luminosity", BlendMode.LUMINOSITY },
  { "addition", BlendMode.ADDITION },
  { "subtract", BlendMode.SUBTRACT },
  { "divide", BlendMode.DIVIDE },
}

for _, entry in ipairs(blend_modes) do
  local s = Sprite(8, 8, ColorMode.RGB)
  local bottom = s.layers[1]
  bottom.name = "bottom"
  paint(s, bottom, 1, gradient)
  local top = s:newLayer()
  top.name = "top"
  top.blendMode = entry[2]
  paint(s, top, 1, overlay_pattern)
  save(s, "blend_" .. entry[1])
end

-- blend_alpha: every blend mode over a partially transparent backdrop, with layer and cel
-- opacity, one 8 px wide column per mode. Each mode layer only paints its own column.
do
  local w = 8
  local s = Sprite(w * #blend_modes, 16, ColorMode.RGB)
  local bottom = s.layers[1]
  bottom.name = "backdrop"
  paint(s, bottom, 1, function(x, y)
    return pc.rgba((x * 16 + 3) % 256, y * 15, (200 + x * 7) % 256, (x * 17 + y * 5) % 256)
  end)
  for i, entry in ipairs(blend_modes) do
    local layer = s:newLayer()
    layer.name = entry[1]
    layer.blendMode = entry[2]
    layer.opacity = 201
    local x0 = (i - 1) * w
    local cel = paint(s, layer, 1, function(x, y)
      if x < x0 or x >= x0 + w then return nil end
      local lx = x - x0
      return pc.rgba(255 - y * 13, lx * 32, (lx * y * 11) % 256, 30 + y * 14)
    end)
    cel.opacity = 173
  end
  save(s, "blend_alpha")
end

-- groups_nested: group inside group and a hidden child. Group opacity is not authored: in
-- Aseprite 1.3.18 the Lua API reports nil opacity for group layers and ignores assignments.
do
  local s = Sprite(16, 16, ColorMode.RGB)
  local bg = s.layers[1]
  bg.name = "bg"
  paint(s, bg, 1, function(x, y) return pc.rgba(x * 15, y * 15, 128, 255) end)

  local outer = s:newGroup()
  outer.name = "outer"

  local a = s:newLayer()
  a.name = "a"
  a.parent = outer
  paint(s, a, 1, function(x, y) if x < 10 then return pc.rgba(255, 0, 0, 200) end end)

  local inner = s:newGroup()
  inner.name = "inner"
  inner.parent = outer

  local b = s:newLayer()
  b.name = "b"
  b.parent = inner
  paint(s, b, 1, function(x, y) if y > 5 then return pc.rgba(0, 255, 0, 180) end end)

  local hidden = s:newLayer()
  hidden.name = "hidden"
  hidden.parent = inner
  hidden.isVisible = false
  paint(s, hidden, 1, function(x, y) return pc.rgba(255, 255, 255, 255) end)

  save(s, "groups_nested")
end

-- linked_cels: frames 2..4 (1-based) share frame 1's cel via the LinkCels command.
do
  local s = Sprite(8, 8, ColorMode.RGB)
  local l = s.layers[1]
  paint(s, l, 1, function(x, y) if (x + y) % 2 == 0 then return pc.rgba(200, 50, 50, 255) end end)
  local other = s:newLayer()
  other.name = "moving"
  for i = 2, 4 do s:newEmptyFrame() end
  for f = 1, 4 do
    s:newCel(other, f, (function()
      local img = Image(2, 2, ColorMode.RGB)
      img:clear(pc.rgba(0, 0, 255, 255))
      return img
    end)(), Point(f, f))
  end
  local base = l:cel(1)
  for f = 2, 4 do
    s:newCel(l, f, base.image, base.position)
  end
  app.activeSprite = s
  app.range.layers = { l }
  app.range.frames = { s.frames[1], s.frames[2], s.frames[3], s.frames[4] }
  app.command.LinkCels()
  save(s, "linked_cels")
end

-- tags_directions: every direction, repeat counts, and tag colors.
do
  local s = Sprite(8, 8, ColorMode.RGB)
  local l = s.layers[1]
  for i = 2, 8 do s:newEmptyFrame() end
  for f = 1, 8 do
    paint(s, l, f, function(x, y) if x == f - 1 or y == f - 1 then return pc.rgba(f * 30, 255 - f * 30, 90, 255) end end)
  end
  local t1 = s:newTag(1, 2); t1.name = "fwd"; t1.aniDir = AniDir.FORWARD; t1.color = Color { r = 255, g = 0, b = 0 }
  local t2 = s:newTag(3, 4); t2.name = "rev"; t2.aniDir = AniDir.REVERSE; t2.repeats = 2; t2.color = Color { r = 0, g = 200, b = 0 }
  local t3 = s:newTag(5, 6); t3.name = "ping"; t3.aniDir = AniDir.PING_PONG; t3.repeats = 3; t3.color = Color { r = 0, g = 0, b = 255 }
  local t4 = s:newTag(7, 8); t4.name = "pingrev"; t4.aniDir = AniDir.PING_PONG_REVERSE; t4.repeats = 1; t4.color = Color { r = 200, g = 100, b = 0 }
  save(s, "tags_directions")
end

-- opacity: layer opacity 128 plus cel opacity 64.
do
  local s = Sprite(8, 8, ColorMode.RGB)
  local bg = s.layers[1]
  bg.name = "bg"
  paint(s, bg, 1, gradient)
  local top = s:newLayer()
  top.name = "top"
  top.opacity = 128
  local cel = paint(s, top, 1, function(x, y) return pc.rgba(250, 250, 20, 255) end)
  cel.opacity = 64
  save(s, "opacity")
end

-- indexed: indexed mode with transparent index 3.
do
  local s = Sprite(8, 8, ColorMode.INDEXED)
  local pal = Palette(8)
  local colors = {
    { 0, 0, 0 }, { 255, 0, 0 }, { 0, 255, 0 }, { 255, 0, 255 },
    { 0, 0, 255 }, { 255, 255, 0 }, { 0, 255, 255 }, { 255, 255, 255 },
  }
  for i, c in ipairs(colors) do pal:setColor(i - 1, Color { r = c[1], g = c[2], b = c[3], a = 255 }) end
  s:setPalette(pal)
  s.transparentColor = 3
  local l = s.layers[1]
  l.name = "pixels"
  paint(s, l, 1, function(x, y) return (x + y) % 8 end)
  save(s, "indexed")
end

-- grayscale
do
  local s = Sprite(8, 8, ColorMode.GRAY)
  local l = s.layers[1]
  paint(s, l, 1, function(x, y) return pc.graya(x * 32, 255 - y * 24) end)
  local top = s:newLayer()
  top.opacity = 200
  paint(s, top, 1, function(x, y) if x > y then return pc.graya(240, 128) end end)
  save(s, "grayscale")
end

-- tilemap: 16x16 tiles with flips.
do
  local s = Sprite(32, 32, ColorMode.RGB)
  s.gridBounds = Rectangle(0, 0, 16, 16)
  app.activeSprite = s
  app.command.NewLayer { name = "tiles", tilemap = true }
  local layer = app.activeLayer
  local ts = layer.tileset
  for t = 1, 2 do
    local tile = s:newTile(ts)
    local img = Image(16, 16, ColorMode.RGB)
    for y = 0, 15 do
      for x = 0, 15 do
        if x < 8 or y < 4 then
          img:drawPixel(x, y, pc.rgba(x * 16, y * 16, t * 100, 255))
        end
      end
    end
    tile.image = img
  end
  local map = Image(2, 2, ColorMode.TILEMAP)
  local XFLIP, YFLIP, DFLIP = 0x80000000, 0x40000000, 0x20000000
  map:drawPixel(0, 0, pc.tile(1, 0))
  map:drawPixel(1, 0, pc.tile(1, XFLIP))
  map:drawPixel(0, 1, pc.tile(2, YFLIP))
  map:drawPixel(1, 1, pc.tile(2, DFLIP))
  s:newCel(layer, 1, map, Point(0, 0))
  -- Remove the default empty raster layer so the tilemap is the only content.
  s:deleteLayer(s.layers[1])
  save(s, "tilemap")
end

-- slices: one plain, one 9-slice with pivot. The Lua API sets a slice's key for frame 1 only,
-- so per-frame slice keys are not authored here.
do
  local s = Sprite(16, 16, ColorMode.RGB)
  paint(s, s.layers[1], 1, gradient)
  s:newEmptyFrame()
  local plain = s:newSlice(Rectangle(1, 1, 6, 6))
  plain.name = "plain"
  local nine = s:newSlice(Rectangle(4, 4, 10, 10))
  nine.name = "nine"
  nine.center = Rectangle(2, 2, 6, 6)
  nine.pivot = Point(5, 9)
  save(s, "slices")
end

-- user_data: text, color, and properties on sprite, layer, cel, tag, slice, and tileset.
do
  local s = Sprite(16, 16, ColorMode.RGB)
  s.gridBounds = Rectangle(0, 0, 8, 8)
  s.data = "sprite text"
  s.color = Color { r = 10, g = 20, b = 30, a = 255 }
  s.properties.kind = "hero"
  s.properties.hp = 42
  local l = s.layers[1]
  l.name = "art"
  l.data = "layer text"
  l.color = Color { r = 200, g = 0, b = 0, a = 255 }
  l.properties.solid = true
  local cel = paint(s, l, 1, gradient)
  cel.data = "cel text"
  cel.color = Color { r = 0, g = 200, b = 0, a = 255 }
  cel.properties.weight = 1.5
  local tag = s:newTag(1, 1)
  tag.name = "idle"
  tag.data = "tag text"
  tag.color = Color { r = 0, g = 0, b = 200, a = 255 }
  tag.properties.loop = true
  local slice = s:newSlice(Rectangle(2, 2, 4, 4))
  slice.name = "hitbox"
  slice.data = "slice text"
  slice.color = Color { r = 100, g = 100, b = 0, a = 255 }
  slice.properties.damage = 3
  app.activeSprite = s
  app.command.NewLayer { name = "map", tilemap = true }
  local tl = app.activeLayer
  local ts = tl.tileset
  ts.name = "terrain"
  ts.data = "tileset text"
  ts.color = Color { r = 0, g = 100, b = 100, a = 255 }
  ts.properties.biome = "forest"
  local tile = s:newTile(ts)
  local img = Image(8, 8, ColorMode.RGB)
  img:clear(pc.rgba(90, 30, 160, 255))
  tile.image = img
  local map = Image(1, 1, ColorMode.TILEMAP)
  map:drawPixel(0, 0, pc.tile(1, 0))
  s:newCel(tl, 1, map, Point(4, 4))
  save(s, "user_data")
end

-- durations: frames of 10 ms, 100 ms, and 65535 ms.
do
  local s = Sprite(8, 8, ColorMode.RGB)
  local l = s.layers[1]
  s:newEmptyFrame()
  s:newEmptyFrame()
  local ms = { 10, 100, 65535 }
  for f = 1, 3 do
    s.frames[f].duration = ms[f] / 1000
    paint(s, l, f, function(x, y) if x == y + f - 1 then return pc.rgba(255, f * 80, 0, 255) end end)
  end
  save(s, "durations")
end

-- unicode_names: layer and tag names with non-ASCII characters.
do
  local s = Sprite(8, 8, ColorMode.RGB)
  local l = s.layers[1]
  l.name = "Capa ñandú 背景"
  paint(s, l, 1, gradient)
  local l2 = s:newLayer()
  l2.name = "Слой ö"
  paint(s, l2, 1, function(x, y) if x == 3 then return pc.rgba(255, 255, 255, 255) end end)
  local tag = s:newTag(1, 1)
  tag.name = "走る café"
  save(s, "unicode_names")
end

-- sheet_mix: sprite sheet export coverage. Frames with different content bounds (one empty),
-- a hidden layer, a group with a blended child, overlapping tags added out of order, varied
-- durations, and user data on a layer, a cel, a tag, and a slice.
do
  local s = Sprite(12, 10, ColorMode.RGB)
  for _ = 2, 5 do s:newEmptyFrame() end
  local base = s.layers[1]
  base.name = "base"
  base.data = "base text"
  local grp = s:newGroup()
  grp.name = "grp"
  local inner = s:newLayer()
  inner.name = "inner"
  inner.parent = grp
  inner.opacity = 128
  inner.blendMode = BlendMode.MULTIPLY
  local hidden = s:newLayer()
  hidden.name = "hidden"
  hidden.isVisible = false
  local function rect(layer, f, x0, y0, x1, y1, c)
    local img = Image(s.width, s.height, s.colorMode)
    for y = y0, y1 do for x = x0, x1 do img:drawPixel(x, y, c) end end
    return s:newCel(layer, f, img, Point(0, 0))
  end
  local c1 = rect(base, 1, 2, 3, 5, 6, pc.rgba(255, 0, 0, 255))
  c1.data = "cel text"
  rect(base, 2, 0, 0, 11, 9, pc.rgba(0, 255, 0, 255))
  rect(base, 4, 11, 9, 11, 9, pc.rgba(0, 0, 255, 255))
  rect(base, 5, 1, 1, 3, 8, pc.rgba(10, 20, 30, 200))
  rect(inner, 2, 4, 4, 8, 6, pc.rgba(200, 200, 0, 255))
  rect(inner, 5, 6, 0, 9, 2, pc.rgba(0, 200, 200, 255))
  rect(hidden, 1, 0, 0, 11, 9, pc.rgba(255, 255, 255, 255))
  s.frames[1].duration = 0.05
  s.frames[3].duration = 0.2
  local jump = s:newTag(3, 5)
  jump.name = "jump"
  jump.aniDir = AniDir.PING_PONG
  jump.repeats = 2
  jump.color = Color { r = 0, g = 0, b = 0, a = 0 }
  local walk = s:newTag(1, 3)
  walk.name = "walk"
  walk.data = "walk text"
  walk.color = Color { r = 10, g = 200, b = 30, a = 255 }
  local short = s:newTag(1, 1)
  short.name = "short"
  local hit = s:newSlice(Rectangle(1, 1, 4, 4))
  hit.name = "hit"
  hit.color = Color { r = 0, g = 0, b = 255, a = 255 }
  save(s, "sheet_mix")
end
