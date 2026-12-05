<script module>
  export const VERSION = 'v1';
  let calls = 0;
  export function bump() {
    calls += 1;
    return calls;
  }
</script>

<script>
  let n = $state(0);
</script>

<p>{VERSION}/{n}</p>
