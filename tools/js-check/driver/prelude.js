// What the benchmark files expect to find, and nothing more, so that the same
// files run in a bare engine and in a full command line shell.
var __lines = [];
var __started = 0;
var __stopped = 0;
var __failure = "";

var print = function () {
  var words = [];
  for (var i = 0; i < arguments.length; i++) words.push(String(arguments[i]));
  __lines.push(words.join(" "));
};
var console = { log: print, info: print, warn: print, error: print, debug: print, assert: function () {} };
var performance = typeof performance === "object" && performance ? performance : { now: Date.now };
var isInBrowser = false;

// Compiled programs decide by the name `print` that they are in a command line
// shell, and then keep a reference to its file reader without calling it.
var read = function (name) { throw new Error("there are no files here: " + name); };

var __now = typeof performance.now === "function"
  ? function () { return performance.now(); }
  : function () { return Date.now(); };

// The suites check their answers, and their answers depend on this exact
// sequence, which is the one their own drivers put in place of Math.random.
(function () {
  var seed = 49734321;
  Math.random = function () {
    seed = ((seed + 0x7ed55d16) + (seed << 12)) & 0xffffffff;
    seed = ((seed ^ 0xc761c23c) ^ (seed >>> 19)) & 0xffffffff;
    seed = ((seed + 0x165667b1) + (seed << 5)) & 0xffffffff;
    seed = ((seed + 0xd3a2646c) ^ (seed << 9)) & 0xffffffff;
    seed = ((seed + 0xfd7046c5) + (seed << 3)) & 0xffffffff;
    seed = ((seed ^ 0xb55a4f09) ^ (seed >>> 16)) & 0xffffffff;
    return (seed >>> 0) / 0x100000000;
  };
  Math.random.__resetSeed = function () { seed = 49734321; };
})();

// Called last, by every shell. The first line is the result and the rest is
// whatever the benchmark had to say.
function __report() {
  if (__failure) return "failed " + __failure;
  if (!__stopped) return "failed never finished";
  return "ms " + (__stopped - __started) + "\n" + __lines.slice(0, 40).join("\n");
}
