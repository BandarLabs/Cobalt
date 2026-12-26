// Runs whichever suites were loaded through the harness's own deterministic
// mode, which does a set number of rounds instead of as many as fit in a
// second. Counting work instead of filling time is what lets engines be
// compared by what they spent. The counts in the files are meant for compiled
// code, so an interpreter does one round in twenty five.
(function () {
  BenchmarkSuite.config.doWarmup = false;
  BenchmarkSuite.config.doDeterministic = true;
  BenchmarkSuite.suites.forEach(function (suite) {
    suite.benchmarks.forEach(function (benchmark) {
      benchmark.deterministicIterations = Math.max(1, Math.round(benchmark.deterministicIterations / 25));
      benchmark.minIterations = 0;
    });
  });
  __started = __now();
  BenchmarkSuite.RunSuites({
    NotifyResult: function (name, result) { print("score", name, result); },
    NotifyError: function (name, error) { __failure = String(error && error.message || error); }
  });
  __stopped = __now();
})();
