test 'uses a real subroutine of the deployment'
call double_it(21, answer)
assert answer = 42
assert len(date()) = 5
