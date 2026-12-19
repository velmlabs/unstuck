import { packageConfig } from '../../vitest.shared';

export default packageConfig({
  environment: 'jsdom',
  exclude: ['src/main.tsx'],
});
