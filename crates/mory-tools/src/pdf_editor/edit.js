// PDF Editor's engine inside MuPDF (`mutool run edit.js job.json`).
// Spec: docs/tools/pdf-editor.md. ES5 only: this runs in MuJS.
//
// The job file is JSON written by pdf_editor/mod.rs: { op, output, result, … }.
// Every op reads its inputs, writes `output` and puts a small JSON answer
// into `result` (page sizes, counts). Coordinates the Rust side sends are
// "visual": points, origin at the page's top-left as it is displayed (its
// /Rotate and box offsets already applied); MuPDF's page transform maps
// PDF space into exactly that space, so its inverse brings marks back.

var job = JSON.parse(readFile(scriptArgs[0]).asString());

function open(path, password) {
  var doc = Document.openDocument(path);
  if (doc.needsPassword()) {
    if (!password || !doc.authenticatePassword(password)) throw new Error("mory:password");
  }
  return doc.asPDF();
}

function answer(value) {
  var buf = new Buffer();
  buf.write(JSON.stringify(value));
  buf.save(job.result);
}

function save(doc, path) {
  doc.save(path || job.output, "garbage=compact,compress,compress-fonts,compress-images");
}

// ---- page geometry -------------------------------------------------------------

function pageInfo(doc, i) {
  var page = doc.loadPage(i);
  var b = page.getBounds();
  var rot = page.getObject().getInheritable("Rotate");
  rot = rot && rot.isNumber() ? ((rot.valueOf() % 360) + 360) % 360 : 0;
  return { width: b[2] - b[0], height: b[3] - b[1], rotation: rot };
}

// Pages checked for text: enough to tell a scan from a text PDF.
var TEXT_PAGES = 30;

function infoOf(doc) {
  var pages = [];
  var n = doc.countPages();
  for (var i = 0; i < n; i++) pages.push(pageInfo(doc, i));
  var encrypt = doc.getTrailer().get("Encrypt");
  var text = false;
  for (var j = 0; j < Math.min(n, TEXT_PAGES) && !text; j++) {
    try {
      text = /\S/.test(doc.loadPage(j).toStructuredText().asText());
    } catch (e) {
      // A page MuPDF cannot read has no text worth searching.
    }
  }
  return {
    pages: pages,
    repaired: doc.wasRepaired(),
    encrypted: !!encrypt && !encrypt.isNull(),
    hasText: text,
  };
}

/// Inverse of an affine matrix [a b c d e f].
function invert(m) {
  var det = m[0] * m[3] - m[1] * m[2];
  return [
    m[3] / det, -m[1] / det, -m[2] / det, m[0] / det,
    (m[2] * m[5] - m[3] * m[4]) / det, (m[1] * m[4] - m[0] * m[5]) / det,
  ];
}

function num(v) {
  return (Math.round(v * 10000) / 10000).toString();
}

function matrix(m) {
  return m.map(num).join(" ") + " cm";
}

/// A visual-space point into PDF space.
function toPdf(m, x, y) {
  return [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]];
}

// ---- resources and content ------------------------------------------------------

function dictOf(doc, parent, key) {
  var d = parent.get(key);
  if (!d || d.isNull()) {
    d = doc.newDictionary();
    parent.put(key, d);
  } else if (d.isIndirect()) {
    // Shared with other pages: give this page its own copy to add to.
    var copy = doc.newDictionary();
    d.forEach(function (v, k) { copy.put(k, v); });
    parent.put(key, copy);
    d = copy;
  }
  return d;
}

/// The page's own Resources (not an inherited or shared one).
function resourcesOf(doc, pageObj) {
  var res = pageObj.get("Resources");
  if (!res || res.isNull()) res = pageObj.getInheritable("Resources");
  var own = doc.newDictionary();
  if (res && !res.isNull()) res.forEach(function (v, k) { own.put(k, v); });
  pageObj.put("Resources", own);
  return own;
}

/// Wraps the page's content in q … Q and appends `content` drawn in
/// visual space.
function appendContent(doc, page, content) {
  var obj = page.getObject();
  var inv = invert(page.getTransform());
  var old = obj.get("Contents");
  var list = doc.newArray();
  list.push(doc.addStream("q\n", null));
  if (old && old.isArray()) {
    for (var i = 0; i < old.length; i++) list.push(old.get(i));
  } else if (old && !old.isNull()) {
    list.push(old);
  }
  list.push(doc.addStream("\nQ\n", null));
  list.push(doc.addStream("q " + matrix(inv) + "\n" + content + "\nQ\n", null));
  obj.put("Contents", list);
}

var counter = 0;
function name(prefix) {
  counter += 1;
  return "Mory" + prefix + counter;
}

function Painter(doc) {
  this.doc = doc;
  this.fonts = {}; // path → { font, ref }
  this.images = {}; // path → ref
  this.states = {}; // opacity → ref
}

Painter.prototype.font = function (path) {
  if (!this.fonts[path]) {
    var font = new Font(path, path);
    this.fonts[path] = { font: font, ref: this.doc.addFont(font) };
  }
  return this.fonts[path];
};

Painter.prototype.image = function (path) {
  if (!this.images[path]) this.images[path] = this.doc.addImage(new Image(path));
  return this.images[path];
};

Painter.prototype.state = function (opacity) {
  var key = num(opacity);
  if (!this.states[key]) {
    var gs = this.doc.newDictionary();
    gs.put("ca", opacity);
    gs.put("CA", opacity);
    this.states[key] = this.doc.addObject(gs);
  }
  return this.states[key];
};

function codePoints(text) {
  var out = [];
  for (var i = 0; i < text.length; i++) {
    var c = text.charCodeAt(i);
    if (c >= 0xd800 && c < 0xdc00 && i + 1 < text.length) {
      var d = text.charCodeAt(i + 1);
      if (d >= 0xdc00 && d < 0xe000) {
        out.push(0x10000 + ((c - 0xd800) << 10) + (d - 0xdc00));
        i++;
        continue;
      }
    }
    out.push(c);
  }
  return out;
}

function hex4(n) {
  return ("0000" + n.toString(16)).slice(-4);
}

/// Text as runs of one font each: the chosen font, then the fallbacks for
/// characters it has no glyph for. A run's parts are glyph hex strings and,
/// for spaces, gaps (in 1/1000 of the size) so that extracted text gets a
/// plain space rather than whatever the font's space glyph maps back to.
/// Returns { runs, width } at size 1.
Painter.prototype.shape = function (text, fontPath, fallbacks) {
  var self = this;
  var chain = [fontPath].concat(fallbacks || []);
  var runs = [];
  var width = 0;
  function run(font) {
    var last = runs[runs.length - 1];
    if (!last || last.font !== font) {
      last = { font: font, parts: [] };
      runs.push(last);
    }
    return last;
  }
  // Spaces wait for the next character, so the gap goes into its run and
  // is measured in its font (text extraction reads it against that font).
  var spaces = 0;
  function gap(font, count) {
    var f = self.font(font).font;
    var adv = f.advanceGlyph(f.encodeCharacter(32), 0) || 0.25;
    run(font).parts.push(-adv * 1000 * count);
    width += adv * count;
  }
  codePoints(text).forEach(function (cp) {
    if (cp === 32) {
      spaces += 1;
      return;
    }
    var pick = chain[0];
    var gid = self.font(pick).font.encodeCharacter(cp);
    for (var i = 0; i < chain.length && gid === 0; i++) {
      var g = self.font(chain[i]).font.encodeCharacter(cp);
      if (g > 0) {
        pick = chain[i];
        gid = g;
      }
    }
    if (spaces) {
      gap(pick, spaces);
      spaces = 0;
    }
    var parts = run(pick).parts;
    if (typeof parts[parts.length - 1] === "string") parts[parts.length - 1] += hex4(gid);
    else parts.push(hex4(gid));
    width += self.font(pick).font.advanceGlyph(gid, 0);
  });
  if (spaces) gap(runs.length ? runs[runs.length - 1].font : chain[0], spaces);
  return { runs: runs, width: width };
};

function rgb(c) {
  return num(c[0] / 255) + " " + num(c[1] / 255) + " " + num(c[2] / 255);
}

/// Rotation (degrees, clockwise as seen) about (x, y), in visual space.
function place(x, y, degrees) {
  var r = (degrees || 0) * Math.PI / 180;
  var c = Math.cos(r);
  var s = Math.sin(r);
  return matrix([c, s, -s, c, x, y]);
}

/// Content for the marks of one page; registers what they use in `res`.
Painter.prototype.paint = function (res, marks) {
  var self = this;
  var doc = this.doc;
  var fonts = dictOf(doc, res, "Font");
  var xobjects = dictOf(doc, res, "XObject");
  var states = dictOf(doc, res, "ExtGState");
  var out = [];
  marks.forEach(function (m) {
    var opacity = m.opacity === undefined ? 1 : m.opacity;
    var gs = name("G");
    states.put(gs, self.state(opacity));
    out.push("q /" + gs + " gs");
    if (m.kind === "text") {
      var shaped = self.shape(m.text, m.font, m.fallbacks);
      var width = shaped.width * m.size;
      var dx = m.anchor === "center" ? -width / 2 : m.anchor === "right" ? -width : 0;
      out.push(place(m.x, m.y, m.rotation));
      out.push(rgb(m.color) + " rg BT");
      out.push("1 0 0 -1 " + num(dx) + " 0 Tm");
      shaped.runs.forEach(function (run) {
        var f = name("F");
        fonts.put(f, self.font(run.font).ref);
        var items = run.parts.map(function (p) { return typeof p === "string" ? "<" + p + ">" : num(p); });
        out.push("/" + f + " " + num(m.size) + " Tf [" + items.join(" ") + "] TJ");
      });
      out.push("ET");
    } else if (m.kind === "image") {
      var im = name("I");
      xobjects.put(im, self.image(m.path));
      out.push(place(m.x + m.width / 2, m.y + m.height / 2, m.rotation));
      out.push(matrix([m.width, 0, 0, -m.height, -m.width / 2, m.height / 2]) + " /" + im + " Do");
    } else if (m.kind === "rect" || m.kind === "ellipse") {
      out.push(place(m.x + m.width / 2, m.y + m.height / 2, m.rotation));
      var w = m.width / 2;
      var h = m.height / 2;
      if (m.kind === "rect") {
        out.push(num(-w) + " " + num(-h) + " " + num(m.width) + " " + num(m.height) + " re");
      } else {
        // Four Bézier quarters; k is the usual circle constant.
        var k = 0.5523;
        out.push(num(w) + " 0 m");
        out.push([w, h * k, w * k, h, 0, h].map(num).join(" ") + " c");
        out.push([-w * k, h, -w, h * k, -w, 0].map(num).join(" ") + " c");
        out.push([-w, -h * k, -w * k, -h, 0, -h].map(num).join(" ") + " c");
        out.push([w * k, -h, w, -h * k, w, 0].map(num).join(" ") + " c h");
      }
      if (m.fill) out.push(rgb(m.fill) + " rg");
      if (m.stroke) out.push(rgb(m.stroke) + " RG " + num(m.lineWidth || 1) + " w");
      out.push(m.fill && m.stroke ? "B" : m.fill ? "f" : "S");
    } else if (m.kind === "line" || m.kind === "ink") {
      var strokes = m.kind === "line" ? [[[m.x1, m.y1], [m.x2, m.y2]]] : m.strokes;
      out.push(rgb(m.color) + " RG " + num(m.lineWidth || 1) + " w 1 J 1 j");
      strokes.forEach(function (s) {
        if (s.length === 0) return;
        out.push(num(s[0][0]) + " " + num(s[0][1]) + " m");
        if (s.length === 1) out.push(num(s[0][0] + 0.01) + " " + num(s[0][1]) + " l");
        for (var i = 1; i < s.length; i++) out.push(num(s[i][0]) + " " + num(s[i][1]) + " l");
        out.push("S");
      });
    }
    out.push("Q");
  });
  return out.join("\n");
};

/// Draws `marks` (each with its 0-based `page`) onto `doc`.
function stamp(doc, marks) {
  var painter = new Painter(doc);
  var byPage = {};
  marks.forEach(function (m) {
    (byPage[m.page] = byPage[m.page] || []).push(m);
  });
  for (var key in byPage) {
    var i = parseInt(key, 10);
    if (i < 0 || i >= doc.countPages()) continue;
    var page = doc.loadPage(i);
    var res = resourcesOf(doc, page.getObject());
    appendContent(doc, page, painter.paint(res, byPage[key]));
  }
  // A whole system font is hundreds of KB: keep only the glyphs drawn.
  if (Object.keys(painter.fonts).length) doc.subsetFonts();
}

// ---- ops -------------------------------------------------------------------------

/// A new document from pages of several (and blank ones), each turned by
/// a multiple of 90°.
function assemble(pages, sources) {
  var out = new PDFDocument();
  var opened = {};
  pages.forEach(function (p) {
    if (p.kind === "blank") {
      out.insertPage(-1, out.addPage([0, 0, p.width, p.height], 0, out.newDictionary(), ""));
      return;
    }
    if (p.kind === "image") {
      // The page takes the picture's shape, its long side as long as A4's.
      var img = new Image(p.path);
      var scale = 842 / Math.max(img.getWidth(), img.getHeight());
      var w = Math.round(img.getWidth() * scale * 100) / 100;
      var h = Math.round(img.getHeight() * scale * 100) / 100;
      var xobjects = out.newDictionary();
      xobjects.put("Im0", out.addImage(img));
      var res = out.newDictionary();
      res.put("XObject", xobjects);
      var content = "q " + num(w) + " 0 0 " + num(h) + " 0 0 cm /Im0 Do Q";
      out.insertPage(-1, out.addPage([0, 0, w, h], 0, res, content));
      return;
    }
    if (!opened[p.path]) opened[p.path] = open(p.path, sources && sources[p.path]);
    out.graftPage(-1, opened[p.path], p.index);
    if (p.rotate) {
      var obj = out.findPage(out.countPages() - 1);
      var cur = obj.getInheritable("Rotate");
      cur = cur && cur.isNumber() ? cur.valueOf() : 0;
      obj.put("Rotate", (((cur + p.rotate) % 360) + 360) % 360);
    }
  });
  return out;
}

function crop(doc, pages, rect) {
  pages.forEach(function (i) {
    var page = doc.loadPage(i);
    var b = page.getBounds();
    var w = b[2] - b[0];
    var h = b[3] - b[1];
    var inv = invert(page.getTransform());
    var a = toPdf(inv, b[0] + rect[0] * w, b[1] + rect[1] * h);
    var c = toPdf(inv, b[0] + rect[2] * w, b[1] + rect[3] * h);
    var box = [Math.min(a[0], c[0]), Math.min(a[1], c[1]), Math.max(a[0], c[0]), Math.max(a[1], c[1])];
    var obj = page.getObject();
    var arr = doc.newArray();
    box.forEach(function (v) { arr.push(v); });
    obj.put("CropBox", arr);
    // A TrimBox / ArtBox / BleedBox larger than the crop would confuse viewers.
    obj.delete("TrimBox");
    obj.delete("ArtBox");
    obj.delete("BleedBox");
  });
}

function redact(doc, areas) {
  var byPage = {};
  areas.forEach(function (a) {
    (byPage[a.page] = byPage[a.page] || []).push(a);
  });
  for (var key in byPage) {
    var page = doc.loadPage(parseInt(key, 10));
    byPage[key].forEach(function (a) {
      var annot = page.createAnnotation("Redact");
      annot.setRect([a.x, a.y, a.x + a.width, a.y + a.height]);
      annot.update();
    });
    // Black boxes; pictures lose the covered pixels, line art and text under
    // the area are removed from the content, not just covered.
    page.applyRedactions(true, 2, 2, 0);
  }
}

/// Text lines with their boxes, per page (Compare PDF).
function text(doc) {
  var pages = [];
  for (var i = 0; i < doc.countPages(); i++) {
    var st = doc.loadPage(i).toStructuredText("preserve-whitespace");
    var data = JSON.parse(st.asJSON(1));
    var lines = [];
    (data.blocks || []).forEach(function (block) {
      (block.lines || []).forEach(function (line) {
        var t = line.text;
        if (t === undefined && line.spans) t = line.spans.map(function (s) { return s.text; }).join("");
        if (!t || !t.replace(/\s+/g, "")) return;
        var bb = line.bbox;
        lines.push({ text: t, x: bb.x, y: bb.y, width: bb.w, height: bb.h });
      });
    });
    pages.push(lines);
  }
  return pages;
}

var doc;
switch (job.op) {
  case "info":
    var d = Document.openDocument(job.input);
    if (d.needsPassword() && !(job.password && d.authenticatePassword(job.password))) {
      answer({ pages: [], needsPassword: true });
      break;
    }
    var info = infoOf(d.asPDF());
    info.needsPassword = false;
    answer(info);
    break;
  case "assemble":
    doc = assemble(job.pages, job.passwords);
    save(doc);
    answer(infoOf(doc));
    break;
  case "split":
    var passwords = {};
    passwords[job.input] = job.password;
    job.parts.forEach(function (part, n) {
      var pieces = part.map(function (i) { return { kind: "page", path: job.input, index: i }; });
      save(assemble(pieces, passwords), job.outputs[n]);
    });
    answer({ pages: [] });
    break;
  case "stamp":
    doc = open(job.input, job.password);
    stamp(doc, job.marks);
    save(doc);
    answer(infoOf(doc));
    break;
  case "crop":
    doc = open(job.input, job.password);
    crop(doc, job.pages, job.rect);
    save(doc);
    answer(infoOf(doc));
    break;
  case "redact":
    doc = open(job.input, job.password);
    redact(doc, job.areas);
    save(doc);
    answer(infoOf(doc));
    break;
  case "text":
    answer({ text: text(open(job.input, job.password)) });
    break;
  default:
    throw new Error("unknown op " + job.op);
}
