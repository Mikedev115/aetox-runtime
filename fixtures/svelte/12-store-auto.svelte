<script>
  import { writable } from 'svelte/store';
  const count = writable(0);
</script>

<p>{$count}</p>
<button onclick={() => count.set(1)}>set</button>
