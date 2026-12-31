import test from 'node:test'
import assert from 'node:assert/strict'
import { feedback } from './feedback.js'

function setup(t) {
  t.mock.timers.enable({apis:['setTimeout']})
  let visible
  const notices = feedback((...state) => { visible = state })
  return {...notices, tick:ms => t.mock.timers.tick(ms),
    expect:(text = '', kind = '', more = 0) => assert.deepEqual(visible, [text, kind, more])}
}

test('temporary feedback reveals pending errors newest first without losing duplicates', t => {
  const {show, expect, tick, dismiss} = setup(t)
  show('A', 'error')
  show('B', 'error')
  show('B', 'error')
  expect('B','error',2)
  dismiss()
  show('C', 'success')
  tick(2999)
  expect('C','success',2)
  tick(1)
  expect('B','error',1)
  show('D')
  tick(4999)
  expect('D','info',2)
  tick(1)
  dismiss()
  tick(60000)
  expect('A','error')
  dismiss()
  expect()
})

test('dismissal, replacement and workspace changes invalidate old timers', t => {
  const {show, expect, tick, dismiss, reset} = setup(t)
  show('A','error')
  show('B','success')
  dismiss()
  expect('A','error')
  show('C','success')
  tick(2000)
  show('D')
  tick(1000)
  expect('D','info',1)
  show('E','error')
  tick(5000)
  expect('E','error',1)
  show('F')
  reset()
  tick(5000)
  expect()
})
