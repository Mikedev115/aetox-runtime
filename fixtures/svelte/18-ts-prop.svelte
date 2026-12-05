<script lang="ts">
  let { label, count = 0 }: { label: string; count?: number } = $props();
</script>

<p>{label} {count}</p>
