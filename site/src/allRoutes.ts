import { ROUTES_DATA, type RouteEntry } from './generated/routesData';
import { BLOG_ROUTES_DATA, type BlogRouteEntry } from './generated/blogData';

export type AnyRouteEntry = RouteEntry & Partial<BlogRouteEntry>;

export const ALL_ROUTES_DATA: Record<string, AnyRouteEntry> = {
  ...ROUTES_DATA,
  ...BLOG_ROUTES_DATA,
};
