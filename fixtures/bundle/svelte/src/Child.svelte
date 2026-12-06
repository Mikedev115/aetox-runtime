<script lang="ts">
  let { label = 'child' }: { label?: string } = $props()
</script>

<p>{label}</p>

<style>
  p {
    font-weight: 600;
  }
</style>
