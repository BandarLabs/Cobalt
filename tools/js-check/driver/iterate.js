// Runs a class with a runIteration method the way its suite's driver does, but
// a fixed number of times. __iterations comes from the runner.
(function () {
  var benchmark = new Benchmark(__iterations);
  var waits = false;
  var left = __iterations;

  function prepare() {
    if (benchmark.prepareForNextIteration) benchmark.prepareForNextIteration();
    Math.random.__resetSeed();
  }
  function finish() {
    __stopped = __now();
    if (benchmark.validate) benchmark.validate(__iterations);
  }
  function fail(error) {
    __failure = String(error && error.message || error) || "threw nothing";
  }
  // Only a benchmark that hands back a promise is waited for, so the others do
  // not measure promises they never asked for.
  function next() {
    while (left > 0) {
      left--;
      prepare();
      var result = benchmark.runIteration();
      if (result && typeof result.then === "function") {
        result.then(next).then(undefined, fail);
        return;
      }
    }
    finish();
  }
  function start() {
    __started = __now();
    next();
  }

  try {
    var ready = benchmark.init ? benchmark.init() : undefined;
    if (ready && typeof ready.then === "function") ready.then(start).then(undefined, fail);
    else start();
  } catch (error) {
    fail(error);
  }
})();
