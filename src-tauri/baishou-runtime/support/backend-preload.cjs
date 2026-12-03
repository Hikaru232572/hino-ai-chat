'use strict'
// The fixed backend calls process.exit(0) after disposing its resources. On
// Windows that can tear down libuv while libsql's async close is in flight.
// Let successful shutdown drain naturally; preserve all error exits unchanged.
const originalExit = process.exit
process.exit = function (code) {
  if (code === 0) { process.exitCode = 0; return }
  return originalExit.call(process, code)
}
